//! Manajemen proses service (Apache, Nginx, PHP, MySQL, dan service kustom).
//!
//! Prinsip:
//! - Port dicek dulu. Kalau bentrok, Larasan tidak menyalakan apa pun dan
//!   melaporkan PID pemakainya.
//! - Setiap service menulis log ke `logs/<id>.log`, jadi kegagalan start bisa
//!   dibaca, bukan ditebak.
//! - Saat aplikasi ditutup, semua proses dimatikan termasuk anak-anaknya.
//! - PID dicatat di `data/run/<id>.pid` supaya sisa proses dari sesi yang
//!   crash bisa dibersihkan saat aplikasi dibuka lagi.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;
use crate::ports;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceSpec {
    pub id: String,
    pub display: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// Port yang harus bebas sebelum service dinyalakan.
    pub ports: Vec<u16>,
    /// Port yang dipakai untuk menandai service siap menerima koneksi.
    pub ready_port: Option<u16>,
    pub ready_timeout_secs: u64,
    /// Service database: proses yang lambat siap tidak dibunuh saat timeout.
    #[serde(default)]
    pub never_kill_on_timeout: bool,
    /// Nama berkas log, kalau berbeda dari id.
    ///
    /// Service dari Procfile memakai nama situs, supaya keluarannya masuk ke
    /// log situs itu. Ini juga menghindari id berbentuk `situs:nama` dipakai
    /// sebagai nama berkas: titik dua bukan karakter yang sah di nama berkas
    /// Windows.
    #[serde(default)]
    pub log_name: Option<String>,
}

impl ServiceSpec {
    pub fn new(
        id: impl Into<String>,
        display: impl Into<String>,
        program: impl Into<PathBuf>,
        cwd: impl Into<PathBuf>,
    ) -> Self {
        Self {
            id: id.into(),
            display: display.into(),
            program: program.into(),
            args: Vec::new(),
            cwd: cwd.into(),
            env: Vec::new(),
            ports: Vec::new(),
            ready_port: None,
            ready_timeout_secs: 20,
            never_kill_on_timeout: false,
            log_name: None,
        }
    }

    pub fn arg(mut self, value: impl Into<String>) -> Self {
        self.args.push(value.into());
        self
    }

    /// Menyimpan log service ini ke `logs/<nama>.log`, bukan ke id-nya.
    pub fn log_name(mut self, value: impl Into<String>) -> Self {
        self.log_name = Some(value.into());
        self
    }

    pub fn port(mut self, value: u16) -> Self {
        self.ports.push(value);
        self
    }

    pub fn ready_port(mut self, value: u16, timeout_secs: u64) -> Self {
        self.ready_port = Some(value);
        self.ready_timeout_secs = timeout_secs;
        self
    }

    /// Service database: proses yang lambat siap (membuat tabel sistem,
    /// memindai antivirus pada datadir baru) tidak boleh dibunuh, karena
    /// mematikan mysqld/initdb di tengah inisialisasi merusak datadir.
    pub fn patient(mut self) -> Self {
        self.never_kill_on_timeout = true;
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

/// Apakah program ditulis sebagai nama saja (`node`, `sleep`), bukan path.
///
/// Hanya nama saja yang dicari di PATH. Program lain sudah menunjuk satu
/// berkas tertentu, dan mencarinya di PATH akan menebak-nebak.
fn nama_saja(program: &Path) -> bool {
    let mut bagian = program.components();
    matches!(bagian.next(), Some(std::path::Component::Normal(_))) && bagian.next().is_none()
}

/// Apakah berkas ini bisa dijalankan sebagai program.
fn bisa_dijalankan(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Mencari program bernama saja di PATH.
///
/// `path_var` dan `pathext` diterima sebagai parameter supaya bisa diuji tanpa
/// mengubah environment proses. Di Windows, PATHEXT dipakai seperti yang
/// dilakukan Windows sendiri, jadi `node` menemukan `node.exe`.
fn cari_di_path(
    program: &Path,
    path_var: Option<&std::ffi::OsStr>,
    pathext: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let path_var = path_var?;
    let nama = program.to_string_lossy().to_string();
    let mut calon: Vec<String> = vec![nama.clone()];
    if cfg!(windows) && program.extension().is_none() {
        if let Some(teks) = pathext {
            for akhiran in teks.to_string_lossy().split(';') {
                let akhiran = akhiran.trim().trim_start_matches('.');
                if !akhiran.is_empty() {
                    calon.push(format!("{nama}.{akhiran}"));
                }
            }
        }
    }
    for dir in std::env::split_paths(path_var) {
        // PATH di Windows kadang memuat tanda kutip di sekeliling folder.
        let dir = PathBuf::from(dir.to_string_lossy().trim_matches('"'));
        if dir.as_os_str().is_empty() {
            continue;
        }
        for satu in &calon {
            let jalur = dir.join(satu);
            if bisa_dijalankan(&jalur) {
                return Some(jalur);
            }
        }
    }
    None
}

/// `cari_di_path` dengan PATH dan PATHEXT proses ini.
fn cari_program(program: &Path) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH");
    let pathext = std::env::var_os("PATHEXT");
    cari_di_path(program, path_var.as_deref(), pathext.as_deref())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceStatus {
    pub id: String,
    pub display: String,
    pub running: bool,
    pub pid: Option<u32>,
    /// Port yang harus bebas sebelum service dinyalakan: port yang DIMINTA,
    /// bukan bukti apa yang didengarkan service sekarang.
    pub ports: Vec<u16>,
    pub uptime_secs: Option<u64>,
    pub detail: String,
    /// Apakah layanan ini punya program yang bisa dinyalakan. Diisi engine dari
    /// disk; manager tidak tahu layout, jadi bawaannya `true` - "tidak
    /// terpasang" tidak boleh diklaim tanpa bukti. Teks `detail` TIDAK boleh
    /// dipakai sebagai penanda: teksnya bebas berubah.
    #[serde(default = "terpasang_bawaan")]
    pub installed: bool,
    /// Port yang benar-benar tertulis di konfigurasi service ini, dibaca dari
    /// berkasnya (httpd.conf, nginx.conf, my.ini, postgresql.conf, argumen
    /// `-b`). `None` untuk service yang memang tidak punya berkas konfigurasi.
    /// Daftar `ports` yang kosong berarti berkasnya tidak terbaca, dan UI
    /// menulis "unknown" - bukan mengulang angka pengaturan seolah-olah itu
    /// keadaan.
    ///
    /// Satu tipe untuk semua layanan (port_aktif::PortTerbaca): PostgreSQL
    /// memakai bentuk yang sama supaya UI tidak punya dua cara membaca.
    #[serde(default)]
    pub port_aktif: Option<crate::port_aktif::PortTerbaca>,
}

/// Bawaan `installed` saat data lama dibaca: anggap terpasang, supaya tidak
/// ada layanan yang tiba-tiba disebut "not installed" hanya karena medannya
/// belum ada di berkas.
fn terpasang_bawaan() -> bool {
    true
}

struct Running {
    child: Child,
    started: Instant,
}

/// Menunggu proses benar-benar berhenti. `true` hanya kalau OS sudah
/// melaporkan prosesnya keluar; `false` berarti belum bisa dipastikan.
/// Potongan ekor log untuk pesan galat.
///
/// Pesan "periksa log di ..." memaksa pengguna membuka berkas sendiri, padahal
/// penyebabnya biasanya satu baris di sana. Kalau log tidak bisa dibaca, bagian
/// ini kosong dan pesan aslinya tetap utuh.
fn ekor_log(path: &Path, baris: usize) -> String {
    match crate::logs::tail(path, baris) {
        Ok(lines) if !lines.is_empty() => {
            format!(
                "\nlast {baris} lines of {}:\n{}",
                path.display(),
                lines.join("\n")
            )
        }
        _ => String::new(),
    }
}

fn wait_child_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    // wait() menunggu proses benar-benar dilepas; hasilnya
                    // yang menentukan apakah prosesnya boleh dianggap mati.
                    return child.wait().is_ok();
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return false,
        }
    }
}

pub struct ServiceManager {
    layout: Layout,
    specs: BTreeMap<String, ServiceSpec>,
    running: BTreeMap<String, Running>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct PidRecord {
    pid: u32,
    exe: String,
    started_at: u64,
    ports: Vec<u16>,
}

impl ServiceManager {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            specs: BTreeMap::new(),
            running: BTreeMap::new(),
        }
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn register(&mut self, spec: ServiceSpec) {
        self.specs.insert(spec.id.clone(), spec);
    }

    /// Mengganti daftar spec, dan menghentikan lebih dulu proses yang spec-nya
    /// akan hilang.
    ///
    /// `rebuild_specs()` dulu membuat `ServiceManager` baru, dan itu membuat
    /// aplikasi melupakan Child yang sedang dipegangnya sendiri. Sekarang peta
    /// spec diganti di tempat.
    ///
    /// Proses yang spec-nya hilang (mis. situs terakhir yang memakai satu versi
    /// PHP berganti versi) tidak boleh sekadar dilupakan: Child yang di-drop
    /// tidak membunuh apa pun, jadi prosesnya tetap hidup, memegang portnya, dan
    /// tidak terlihat di UI. Karena itu proses seperti itu dihentikan dengan
    /// urutan yang sama seperti stop biasa. Kalau penghentiannya gagal, spec dan
    /// catatannya dipertahankan supaya masalahnya tetap terlihat.
    ///
    /// Hasilnya catatan untuk banner dan log.
    pub fn replace_specs(&mut self, specs: Vec<ServiceSpec>) -> Vec<String> {
        let mut baru: BTreeMap<String, ServiceSpec> = specs
            .into_iter()
            .map(|spec| (spec.id.clone(), spec))
            .collect();
        let hilang: Vec<String> = self
            .running
            .keys()
            .filter(|id| !baru.contains_key(*id))
            .cloned()
            .collect();

        let mut notes = Vec::new();
        for id in hilang {
            let alasan = "its configuration is gone".to_string();
            match self.stop(&id) {
                Ok(_) => notes.push(format!("stopped {id} because {alasan}")),
                Err(err) => {
                    notes.push(format!(
                        "{id} is still running and could not be stopped: {err}"
                    ));
                    // Spec lama dipertahankan: tanpa spec, layanannya hilang
                    // dari daftar padahal prosesnya masih hidup.
                    if let Some(lama) = self.specs.get(&id) {
                        baru.insert(id.clone(), lama.clone());
                    }
                }
            }
        }
        self.specs = baru;
        notes
    }

    pub fn register_all(&mut self, specs: Vec<ServiceSpec>) {
        for spec in specs {
            self.register(spec);
        }
    }

    pub fn spec(&self, id: &str) -> Option<&ServiceSpec> {
        self.specs.get(id)
    }

    pub fn specs(&self) -> Vec<ServiceSpec> {
        self.specs.values().cloned().collect()
    }

    pub fn is_running(&mut self, id: &str) -> bool {
        self.reap();
        self.running.contains_key(id)
    }

    fn log_path(&self, id: &str) -> PathBuf {
        self.layout.logs().join(format!("{id}.log"))
    }

    pub fn log_path_of(&self, id: &str) -> PathBuf {
        self.log_path(id)
    }

    fn pid_path(&self, id: &str) -> PathBuf {
        self.layout.run_dir().join(format!("{id}.pid"))
    }

    /// Isi berkas PID: bukan hanya angka, supaya pembersih yatim bisa
    /// memastikan proses yang dibunuh memang proses komponen ini.
    fn write_pid_record(&self, id: &str, pid: u32, spec: &ServiceSpec) {
        let record = PidRecord {
            pid,
            // Jalur lengkap, bukan nama berkas: `cleanup_orphans` hanya bisa
            // membedakan PID yang dipakai ulang program lain kalau jalurnya
            // absolut. Nama berkas saja membuat pemeriksaan itu selalu
            // dilewati, sehingga proses lain bernama sama bisa ikut dimatikan.
            exe: spec.program.display().to_string(),
            started_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|delta| delta.as_secs())
                .unwrap_or(0),
            ports: spec.ports.clone(),
        };
        if let Ok(text) = serde_json::to_string(&record) {
            let _ = std::fs::write(self.pid_path(id), text);
        }
    }

    fn open_log(&self, id: &str) -> Result<File> {
        let dir = self.layout.logs();
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let path = self.log_path(id);
        // Rotasi sederhana: satu generasi, supaya folder portable tidak
        // membengkak tanpa batas.
        const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
        if std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0) > MAX_LOG_BYTES {
            let rotated = path.with_extension("log.1");
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(&path, &rotated);
        }
        // Log service memuat keluaran proses luar apa adanya (Apache, PHP,
        // proses Procfile situs), dan keluaran itu bisa memuat apa saja.
        // Izinnya dibatasi seperti berkas sandi saat berkas dibuat.
        let baru = !path.exists();
        let berkas = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| Error::io(&path, e))?;
        if baru {
            crate::secret::restrict_acl(&path)?;
        }
        Ok(berkas)
    }

    pub fn start(&mut self, id: &str) -> Result<ServiceStatus> {
        self.reap();
        if self.running.contains_key(id) {
            // B-09: menyalakan service yang sudah menyala bukan kegagalan.
            // Permintaannya sudah terpenuhi, jadi hasilnya dilaporkan sebagai
            // status, bukan galat: "Start All" dua kali tidak boleh merah.
            let pid = self.running.get(id).map(|item| item.child.id());
            return Ok(self.build_status(
                id,
                pid,
                "already running, so nothing was started".to_string(),
            ));
        }

        let spec = self
            .specs
            .get(id)
            .cloned()
            .ok_or_else(|| Error::UnknownService(id.to_string()))?;

        for port in &spec.ports {
            // Socket yang baru ditutup (TIME_WAIT setelah Restart) sempat
            // membuat bind gagal walau tidak ada proses yang memakainya.
            // Beri waktu sebentar sebelum menyimpulkan port benar-benar sibuk.
            // N-14: hanya InUse yang ditunggu. NeedsPrivilege tidak berubah
            // karena menunggu, dan menunggu 5 detik per port membuat Start All
            // tanpa Administrator diam 25 detik tanpa penjelasan.
            if ports::state(*port) == ports::PortState::InUse {
                ports::wait_until_free(*port, Duration::from_secs(5));
            }
            match ports::state(*port) {
                ports::PortState::Free => {}
                ports::PortState::NeedsPrivilege => {
                    return Err(Error::process(format!(
                        "{} needs Administrator rights to listen on port {port}. Start Larasan as Administrator, or change the port in Preferences",
                        spec.display
                    )));
                }
                ports::PortState::InUse => {
                    let owner = ports::port_owner(*port)
                        .map(|pid| pid.to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    return Err(Error::PortInUse {
                        port: *port,
                        pid: owner,
                    });
                }
            }
        }

        // Perintah Procfile lazim ditulis dengan nama program (`web: node
        // server.js`), jadi nama saja dicari di PATH. Program lain sudah
        // berupa path dan dipakai apa adanya.
        let program = if nama_saja(&spec.program) {
            // PATH milik spec didahulukan: di situlah folder bin komponen
            // Larasan (node, python, php) berada, jadi `web: node server.js`
            // bekerja tanpa Node dipasang global di mesin pengguna.
            let path_spec = spec
                .env
                .iter()
                .find(|(kunci, _)| kunci.eq_ignore_ascii_case("PATH"))
                .map(|(_, nilai)| std::ffi::OsStr::new(nilai.as_str()));
            let pathext = std::env::var_os("PATHEXT");
            let ketemu = match path_spec {
                Some(path) => cari_di_path(&spec.program, Some(path), pathext.as_deref()),
                None => cari_program(&spec.program),
            };
            match ketemu {
                Some(jalur) => jalur,
                None => {
                    return Err(Error::process(format!(
                        "{} was not found in PATH, and no component installed in Larasan provides it. Write the full path to the program in the Procfile, for example: web: C:\\laragon\\bin\\node\\22.11.0\\node.exe server.js",
                        spec.program.display()
                    )))
                }
            }
        } else {
            // Path relatif di Procfile diartikan terhadap folder situs
            // (`spec.cwd`), bukan folder kerja aplikasi: `web: ./jalan.sh`
            // menunjuk skrip yang ada di folder situs. Tanpa ini path relatif
            // tidak pernah bisa dipakai, dan pesannya menyalahkan komponen
            // yang belum terpasang - sebab yang berbeda sama sekali.
            let kandidat = if spec.program.is_absolute() {
                spec.program.clone()
            } else {
                spec.cwd.join(&spec.program)
            };
            if kandidat.is_file() {
                kandidat
            } else {
                return Err(Error::process(format!(
                    "program for {} was not found at {}, and {} does not exist either. Write the full path to the program in the Procfile, or a program name that is in PATH",
                    spec.display,
                    spec.program.display(),
                    kandidat.display()
                )));
            }
        };

        std::fs::create_dir_all(&spec.cwd).map_err(|e| Error::io(&spec.cwd, e))?;

        let nama_log = spec.log_name.clone().unwrap_or_else(|| id.to_string());
        let log = self.open_log(&nama_log)?;
        let log_err = log
            .try_clone()
            .map_err(|e| Error::io(self.log_path(&nama_log), e))?;

        let mut command = Command::new(&program);
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        platform::hide_console(&mut command);

        let child = command.spawn().map_err(|e| {
            Error::process(format!(
                "{} could not be started ({}): {e}",
                spec.display,
                program.display()
            ))
        })?;

        let pid = child.id();
        self.write_pid_record(id, pid, &spec);
        self.running.insert(
            id.to_string(),
            Running {
                child,
                started: Instant::now(),
            },
        );

        let mut detail = format!("running, log at {}", self.log_path(id).display());
        if let Some(ready) = spec.ready_port {
            if ports::wait_until_listening(ready, Duration::from_secs(spec.ready_timeout_secs)) {
                detail = format!("ready on port {ready}");
            } else if self.reap_one(id) {
                return Err(Error::process(format!(
                    "{} stopped before port {ready} was ready. Check the log at {}{}",
                    spec.display,
                    self.log_path(id).display(),
                    ekor_log(&self.log_path(id), 20)
                )));
            } else if spec.never_kill_on_timeout {
                // Database yang lambat siap tetap dibiarkan hidup: mematikan
                // mysqld/initdb di tengah pembuatan tabel sistem merusak
                // datadir. Statusnya jujur: menyala, belum siap.
                detail = format!(
                    "still starting: port {ready} is not ready after {}s. It was left running so the data directory is not damaged; check the log at {}",
                    spec.ready_timeout_secs,
                    self.log_path(id).display()
                );
            } else {
                // Jangan pernah melaporkan "running" untuk proses yang tidak
                // mendengarkan di port-nya: pengguna akan mengira situsnya
                // hidup padahal tidak ada yang menerima koneksi.
                //
                // B-13: catatan proses hanya dilepas setelah prosesnya benar
                // benar berhenti. Kalau kill gagal, membuang catatannya
                // membuat proses itu hilang dari pengawasan sementara port
                // tetap dipegangnya.
                let kill_result = platform::kill_tree(pid);
                let stopped = match self.running.get_mut(id) {
                    Some(running) => wait_child_exit(&mut running.child, Duration::from_secs(10)),
                    None => true,
                };
                if !stopped {
                    let sebab = match kill_result {
                        Ok(()) => "the process was asked to stop but is still running".to_string(),
                        Err(err) => format!("stopping it failed: {err}"),
                    };
                    return Err(Error::process(format!(
                        "{} did not listen on port {ready} within {}s, and {sebab} (PID {pid}). Stop it manually or restart Windows. Check the log at {}{}",
                        spec.display,
                        spec.ready_timeout_secs,
                        self.log_path(id).display(),
                        ekor_log(&self.log_path(id), 20)
                    )));
                }
                self.running.remove(id);
                let _ = std::fs::remove_file(self.pid_path(id));
                return Err(Error::process(format!(
                    "{} did not listen on port {ready} within {}s. Another program may be using that port, or the server configuration is wrong. Check the log at {}{}",
                    spec.display,
                    spec.ready_timeout_secs,
                    self.log_path(id).display(),
                    ekor_log(&self.log_path(id), 20)
                )));
            }
        }

        Ok(self.build_status(id, Some(pid), detail))
    }

    pub fn stop(&mut self, id: &str) -> Result<ServiceStatus> {
        self.reap();
        let Some(mut running) = self.running.remove(id) else {
            // B-09: menghentikan service yang memang tidak menyala bukan galat.
            return Ok(self.build_status(
                id,
                None,
                "not running, so nothing was stopped".to_string(),
            ));
        };

        let pid = running.child.id();
        let kill_result = platform::kill_tree(pid);
        let stopped = wait_child_exit(&mut running.child, Duration::from_secs(10));

        if !stopped {
            // B-03: berkas PID hanya dihapus kalau prosesnya terbukti berhenti.
            // Proses yang masih hidup tetap dipegang catatannya, supaya UI
            // tidak menawarkan "start" untuk port yang masih dipakai.
            let started = running.started;
            self.running.insert(
                id.to_string(),
                Running {
                    child: running.child,
                    started,
                },
            );
            return Err(Error::process(format!(
                "{} (PID {pid}) did not stop; it is still running. Check the log at {}",
                id,
                self.log_path(id).display()
            )));
        }

        let _ = std::fs::remove_file(self.pid_path(id));

        match kill_result {
            Ok(()) => Ok(self.build_status(id, None, "stopped".to_string())),
            Err(err) => Err(err),
        }
    }

    pub fn restart(&mut self, id: &str) -> Result<ServiceStatus> {
        if self.is_running(id) {
            self.stop(id)?;
        }
        std::thread::sleep(Duration::from_millis(300));
        self.start(id)
    }

    pub fn stop_all(&mut self) -> Vec<(String, Result<()>)> {
        let ids: Vec<String> = self.running.keys().cloned().collect();
        let mut report = Vec::new();
        for id in ids {
            let result = self.stop(&id).map(|_| ());
            report.push((id, result));
        }
        report
    }

    /// Memeriksa proses yang sudah stopped sendiri. Mengembalikan id yang
    /// stopped pada pemanggilan ini.
    pub fn reap(&mut self) -> Vec<String> {
        let ids: Vec<String> = self.running.keys().cloned().collect();
        let mut stopped = Vec::new();
        for id in ids {
            if self.reap_one(&id) {
                stopped.push(id);
            }
        }
        stopped
    }

    fn reap_one(&mut self, id: &str) -> bool {
        let (exited, terbukti) = match self.running.get_mut(id) {
            Some(running) => match running.child.try_wait() {
                Ok(Some(_)) => (true, true),
                Ok(None) => (false, false),
                // Tidak bisa dipastikan: catatan proses dilepas supaya UI
                // tidak mengunci tombol Stop, tetapi berkas PID dibiarkan
                // karena prosesnya belum terbukti mati.
                Err(_) => (true, false),
            },
            None => return false,
        };
        if exited {
            self.running.remove(id);
            if terbukti {
                let _ = std::fs::remove_file(self.pid_path(id));
            }
        }
        exited
    }

    fn build_status(&mut self, id: &str, pid: Option<u32>, detail: String) -> ServiceStatus {
        let spec = self.specs.get(id).cloned();
        let uptime = self.running.get(id).map(|r| r.started.elapsed().as_secs());
        ServiceStatus {
            id: id.to_string(),
            display: spec
                .as_ref()
                .map(|s| s.display.clone())
                .unwrap_or_else(|| id.to_string()),
            running: self.running.contains_key(id),
            pid,
            ports: spec.map(|s| s.ports).unwrap_or_default(),
            uptime_secs: uptime,
            detail,
            // Manager tidak tahu layout: engine yang mengisi keadaan terpasang.
            installed: true,
            // Diisi engine dari berkas konfigurasi: manager tidak tahu layout.
            port_aktif: None,
        }
    }

    pub fn status(&mut self, id: &str) -> Result<ServiceStatus> {
        self.reap();
        if !self.specs.contains_key(id) {
            return Err(Error::UnknownService(id.to_string()));
        }
        let pid = self.running.get(id).map(|r| r.child.id());
        let detail = if pid.is_some() {
            format!("running, log at {}", self.log_path(id).display())
        } else {
            "stopped".to_string()
        };
        Ok(self.build_status(id, pid, detail))
    }

    pub fn statuses(&mut self) -> Vec<ServiceStatus> {
        self.reap();
        let ids: Vec<String> = self.specs.keys().cloned().collect();
        let mut out = Vec::new();
        for id in ids {
            let pid = self.running.get(&id).map(|r| r.child.id());
            let detail = if pid.is_some() {
                "running".to_string()
            } else {
                "stopped".to_string()
            };
            out.push(self.build_status(&id, pid, detail));
        }
        out
    }

    /// Keputusan membersihkan satu proses sisa, tanpa menyentuh sistem, supaya
    /// bisa diuji. `exe_cocok` bernilai `None` kalau jalur exe tidak terbaca.
    ///
    /// Proses hanya dihentikan kalau namanya cocok, port yang tercatat masih
    /// dipegangnya, DAN jalur exe-nya bukan jalur lain yang berbeda. PID yang
    /// sudah dipakai ulang program lain bernama sama tidak boleh dimatikan.
    pub fn putuskan_pembersihan(
        nama_cocok: bool,
        exe_cocok: Option<bool>,
        pegang_port: bool,
    ) -> (bool, String) {
        if !nama_cocok {
            return (false, "nama program tidak cocok".to_string());
        }
        if !pegang_port {
            return (false, "port yang tercatat tidak lagi dipegang".to_string());
        }
        if exe_cocok == Some(false) {
            return (
                false,
                "PID dipakai ulang oleh program lain di jalur exe yang berbeda".to_string(),
            );
        }
        (true, "proses sisa sesi sebelumnya".to_string())
    }

    /// Membersihkan proses sisa dari sesi sebelumnya yang mungkin masih
    /// hidup (misalnya aplikasi ditutup paksa).
    ///
    /// Berkas PID berisi {pid, exe, started_at, ports}. Sebelum membunuh,
    /// nama executable proses itu dicocokkan dengan nama program komponen dan
    /// port-nya dipastikan masih dipegang. Kalau tidak cocok — misalnya PID
    /// sudah dipakai ulang oleh aplikasi lain — prosesnya tidak disentuh.
    pub fn cleanup_orphans(&mut self) -> Vec<String> {
        let mut cleaned = Vec::new();
        let ids: Vec<String> = self.specs.keys().cloned().collect();
        for id in ids {
            let pid_path = self.pid_path(&id);
            let text = match std::fs::read_to_string(&pid_path) {
                Ok(text) => text,
                Err(_) => continue,
            };
            let record: PidRecord = match serde_json::from_str(text.trim()) {
                Ok(record) => record,
                Err(_) => {
                    // Berkas lama atau rusak: tidak menyebut PID yang bisa
                    // dipercaya, jadi tidak ada yang dibunuh. Berkasnya pun
                    // dibiarkan, karena menghapusnya tidak membuktikan apa
                    // pun tentang proses yang mungkin masih hidup.
                    continue;
                }
            };
            let spec = match self.specs.get(&id) {
                Some(spec) => spec.clone(),
                None => continue,
            };
            let expected = spec
                .program
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let actual = platform::process_name(record.pid).map(|name| name.to_lowercase());
            let same_program = !expected.is_empty() && actual.as_deref() == Some(expected.as_str());
            // Port yang dicatat saat proses lahir, bukan port dari spec baru:
            // setelah ganti port, spec menunjuk port lain dan sisa proses di
            // port lama tidak akan pernah dikenali.
            let recorded_ports = if record.ports.is_empty() {
                spec.ports.clone()
            } else {
                record.ports.clone()
            };
            // Port harus dipegang PID ini sendiri. Port yang sibuk karena
            // program lain bukan bukti bahwa prosesnya milik komponen kita.
            let still_holds_port = recorded_ports
                .iter()
                .any(|port| ports::port_owner(*port) == Some(record.pid));
            if actual.is_none() {
                // Prosesnya sudah tidak ada: berkas PID hanya sisa, aman
                // dihapus.
                let _ = std::fs::remove_file(&pid_path);
                continue;
            }
            // B-03: nama program saja tidak cukup. PID bisa sudah dipakai
            // ulang oleh program lain bernama sama (mis. httpd.exe milik
            // aplikasi lain) yang kebetulan memegang port yang sama. Jalur exe
            // yang tercatat di berkas PID dipakai untuk membedakannya.
            // Hanya jalur absolut yang bisa dibandingkan: catatan lama bisa
            // berisi nama program saja, dan itu tidak membuktikan apa pun.
            let exe_cocok = if !std::path::Path::new(&record.exe).is_absolute() {
                None
            } else {
                crate::platform::process_exe(record.pid).map(|sekarang| {
                    crate::instance::sama_exe(&sekarang, std::path::Path::new(&record.exe))
                })
            };
            let (boleh, _alasan) =
                Self::putuskan_pembersihan(same_program, exe_cocok, still_holds_port);
            if !boleh {
                // PID itu hidup tetapi bukan proses komponen ini (nomornya
                // sudah dipakai ulang). Tidak ada yang dibunuh, dan berkasnya
                // tetap disimpan sebagai bukti untuk pemeriksaan berikutnya.
                continue;
            }
            // B-03: berkas PID hanya dihapus kalau kill benar-benar berhasil.
            if platform::kill_tree(record.pid).is_ok() {
                cleaned.push(format!("{id} (PID {})", record.pid));
                let _ = std::fs::remove_file(&pid_path);
            }
        }
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b03_pid_dipakai_ulang_tidak_dibersihkan() {
        // Nama cocok dan port masih dipegang, tetapi jalur exe berbeda: PID
        // sudah dipakai ulang program lain bernama sama.
        let (boleh, alasan) = ServiceManager::putuskan_pembersihan(true, Some(false), true);
        assert!(!boleh, "{alasan}");
        assert!(alasan.contains("PID dipakai ulang"), "{alasan}");
        // Jalur exe tidak terbaca: jangan tambah alasan untuk tidak membersihkan.
        assert!(ServiceManager::putuskan_pembersihan(true, None, true).0);
        // Nama tidak cocok: tidak dibersihkan.
        assert!(!ServiceManager::putuskan_pembersihan(false, Some(true), true).0);
        // Port tidak lagi dipegang: tidak dibersihkan.
        assert!(!ServiceManager::putuskan_pembersihan(true, Some(true), false).0);
        // Semua cocok: dibersihkan.
        assert!(ServiceManager::putuskan_pembersihan(true, Some(true), true).0);
    }

    /// Berkas PID harus menyimpan jalur lengkap program, bukan nama berkasnya.
    /// Tanpa jalur lengkap, pemeriksaan PID yang dipakai ulang di
    /// `cleanup_orphans` tidak pernah bisa dijalankan, karena cabang itu hanya
    /// aktif untuk `record.exe` yang absolut.
    #[test]
    fn berkas_pid_menyimpan_jalur_lengkap_program() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let manager = ServiceManager::new(layout.clone());
        let program = layout.root().join("bin").join("apache").join("httpd.exe");
        let spec = ServiceSpec::new("uji-pid", "uji", program.clone(), layout.root());
        manager.write_pid_record("uji-pid", 4242, &spec);

        let text = std::fs::read_to_string(manager.pid_path("uji-pid")).expect("baca berkas pid");
        let record: PidRecord = serde_json::from_str(text.trim()).expect("urai berkas pid");
        assert!(
            std::path::Path::new(&record.exe).is_absolute(),
            "exe harus jalur lengkap, bukan nama berkas: {}",
            record.exe
        );
        assert!(
            crate::testutil::sama_path(std::path::Path::new(&record.exe), &program),
            "exe harus program yang didaftarkan: {} vs {}",
            record.exe,
            program.display()
        );
    }

    #[cfg(unix)]
    fn sleeper(id: &str, layout: &Layout) -> ServiceSpec {
        ServiceSpec::new(id, id, "/bin/sh", layout.root())
            .arg("-c")
            .arg("exec sleep 30")
    }

    /// Proses tidur yang benar-benar ada di OS tempat tes berjalan.
    #[cfg(unix)]
    fn spawn_sleeper() -> std::process::Child {
        std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 30"])
            .spawn()
            .expect("spawn")
    }

    #[cfg(windows)]
    fn spawn_sleeper() -> std::process::Child {
        std::process::Command::new(windows_shell())
            .args(["/c", "ping -n 30 127.0.0.1 > NUL"])
            .spawn()
            .expect("spawn")
    }

    /// Alamat cmd.exe yang benar-benar ada, dipakai tes di Windows.
    ///
    /// Penjaga produksi memeriksa `program.exists()`, jadi nama pendek seperti
    /// "cmd" selalu ditolak. Alamatnya diambil dari ComSpec, dengan cadangan
    /// folder sistem Windows.
    #[cfg(windows)]
    fn windows_shell() -> String {
        std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".to_string())
    }

    #[cfg(windows)]
    fn sleeper(id: &str, layout: &Layout) -> ServiceSpec {
        ServiceSpec::new(id, id, windows_shell(), layout.root())
            .arg("/c")
            .arg("ping -n 30 127.0.0.1 > NUL")
    }

    /// Berkas yang bisa dijalankan di folder uji.
    fn program_uji(dir: &Path, nama: &str) -> PathBuf {
        let path = dir.join(nama);
        std::fs::write(&path, "").expect("program");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("izin");
        }
        path
    }

    #[test]
    fn nama_saja_dibedakan_dari_path() {
        assert!(nama_saja(Path::new("node")));
        assert!(nama_saja(Path::new("node.exe")));
        assert!(!nama_saja(Path::new("/usr/bin/node")));
        assert!(!nama_saja(Path::new("bin/node")));
        assert!(!nama_saja(Path::new("./node")));
    }

    #[test]
    fn program_dicari_di_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let program = program_uji(dir.path(), "node");
        let path_var = std::ffi::OsString::from(dir.path().to_string_lossy().to_string());
        let ketemu = cari_di_path(Path::new("node"), Some(path_var.as_os_str()), None);
        let jalur = ketemu.expect("program harus ditemukan di PATH");
        // Lewat testutil: Windows bisa memberi nama pendek 8.3 atau bentuk
        // kanonik yang berbeda untuk folder yang sama.
        assert!(
            crate::testutil::sama_path(&jalur, &program),
            "yang ditemukan harus berkas yang sama: {} vs {}",
            jalur.display(),
            program.display()
        );

        // Folder lain di PATH tidak menghalangi pencarian di folder berikutnya.
        let kosong = tempfile::tempdir().expect("tempdir");
        let dua = std::env::join_paths([kosong.path(), dir.path()]).expect("gabung");
        let ketemu = cari_di_path(Path::new("node"), Some(&dua), None);
        let jalur = ketemu.expect("program harus ditemukan di PATH");
        // Lewat testutil: Windows bisa memberi nama pendek 8.3 atau bentuk
        // kanonik yang berbeda untuk folder yang sama.
        assert!(
            crate::testutil::sama_path(&jalur, &program),
            "yang ditemukan harus berkas yang sama: {} vs {}",
            jalur.display(),
            program.display()
        );

        // Nama yang tidak ada di PATH tidak ditemukan.
        assert!(cari_di_path(
            Path::new("program-yang-tidak-ada"),
            Some(path_var.as_os_str()),
            None
        )
        .is_none());
    }

    #[test]
    fn pathext_dipakai_untuk_nama_tanpa_akhiran() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = program_uji(dir.path(), "node.exe");
        let path_var = std::ffi::OsString::from(dir.path().to_string_lossy().to_string());
        let pathext = std::ffi::OsString::from(".COM;.EXE;.BAT;.CMD");
        let ketemu = cari_di_path(
            Path::new("node"),
            Some(path_var.as_os_str()),
            Some(pathext.as_os_str()),
        );
        if cfg!(windows) {
            let jalur = ketemu.expect("nama tanpa akhiran harus ditemukan lewat PATHEXT");
            // Huruf besar/kecil tidak dibandingkan: Windows mengembalikan nama
            // seperti yang ada di disk, dan nama berkas di sana tidak peduli
            // huruf besar/kecil.
            assert!(
                jalur.is_file(),
                "yang dikembalikan harus berkas yang ada: {}",
                jalur.display()
            );
            assert!(
                crate::testutil::sama_path(&jalur, &exe),
                "harus node.exe yang dibuat tes: {} vs {}",
                jalur.display(),
                exe.display()
            );
            let nama = jalur
                .file_name()
                .map(|nama| nama.to_string_lossy().to_string())
                .unwrap_or_default();
            assert!(
                nama.eq_ignore_ascii_case("node.exe"),
                "akhiran PATHEXT harus dipakai: {nama}"
            );
        } else {
            // Di Linux PATHEXT bukan aturan sistem, jadi nama dicari apa adanya.
            assert!(ketemu.is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn log_service_hanya_bisa_dibaca_pemiliknya() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));
        manager.start("uji").expect("start");
        manager.stop_all();
        let log_path = layout.logs().join("uji.log");
        let mode = std::fs::metadata(&log_path)
            .expect("log")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o600,
            "log service hanya boleh dibaca pemiliknya, mode: {mode:o}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn perintah_dengan_nama_saja_benar_benar_berjalan() {
        // P1: `web: sleep 40` bentuk yang lazim, dan harus jalan tanpa path.
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(
            ServiceSpec::new("procfile-uji", "procfile uji", "sleep", layout.root())
                .arg("40")
                .log_name("procfile-uji"),
        );
        let status = manager
            .start("procfile-uji")
            .expect("start dengan nama saja");
        assert!(status.running, "detail: {}", status.detail);
        manager.stop_all();
    }

    /// Perintah Procfile lazim menyebut program dengan nama saja
    /// (`web: node server.js`). Folder bin komponen Larasan ada di PATH milik
    /// spec, jadi program itu ditemukan tanpa Node dipasang global di mesin.
    #[cfg(unix)]
    #[test]
    fn program_nama_saja_ditemukan_lewat_path_komponen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let bin = layout.component_version_dir("node", "22.11.0");
        std::fs::create_dir_all(&bin).expect("folder komponen");
        // Nama yang tidak ada di PATH mesin uji, supaya yang diuji benar-benar
        // PATH milik spec dan bukan PATH mesin.
        //
        // Simpul ke program yang sudah ada, bukan skrip yang baru ditulis di
        // sini: berkas yang masih terbuka untuk ditulis tidak bisa dieksekusi
        // selama ada proses lain di crate ini yang sedang fork, dan uji lain
        // menyalakan proses secara paralel. Gejalanya "Text file busy (os error
        // 26)", dan ujinya gagal bukan karena produknya salah. Simpul tidak
        // pernah dibuka untuk ditulis, jadi tidak ada jendela balapan.
        let node = bin.join("larasan-uji-node");
        std::os::unix::fs::symlink("/bin/sleep", &node).expect("simpul ke /bin/sleep");

        let mut manager = ServiceManager::new(layout.clone());
        // Argumen dipakai supaya prosesnya benar-benar menyala sesaat: yang
        // diuji adalah programnya ditemukan, dan `/bin/sleep` tanpa argumen
        // langsung selesai sebelum statusnya sempat dibaca.
        let spec = ServiceSpec::new(
            "situs:web",
            "web (situs)",
            "larasan-uji-node",
            layout.root(),
        )
        .arg("30")
        .env("PATH", bin.to_string_lossy().to_string());
        manager.register(spec);
        manager
            .start("situs:web")
            .expect("node dari folder komponen harus ditemukan lewat PATH spec");
        let status = manager
            .statuses()
            .into_iter()
            .find(|item| item.id == "situs:web")
            .expect("status");
        assert!(status.running, "proses harus menyala: {status:?}");
        manager.stop("situs:web").expect("stop");

        // Tanpa PATH komponen, program yang sama tidak ditemukan: inilah yang
        // terjadi pada pengguna yang memasang Node lewat Larasan.
        let mut tanpa = ServiceManager::new(layout.clone());
        tanpa.register(ServiceSpec::new(
            "situs:tanpa",
            "tanpa path",
            "larasan-uji-node",
            layout.root(),
        ));
        let pesan = tanpa
            .start("situs:tanpa")
            .expect_err("tanpa PATH komponen harus ditolak")
            .to_string();
        assert!(pesan.contains("was not found in PATH"), "{pesan}");
    }

    #[cfg(unix)]
    #[test]
    fn path_relatif_di_procfile_diartikan_terhadap_folder_situs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let situs = layout.www().join("blog");
        std::fs::create_dir_all(&situs).expect("folder situs");
        let skrip = situs.join("jalan.sh");
        std::fs::write(&skrip, "#!/bin/sh\nexit 0\n").expect("skrip");
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let mut manager = ServiceManager::new(layout.clone());
        manager.register(ServiceSpec::new(
            "blog:web",
            "web (blog)",
            "./jalan.sh",
            situs.clone(),
        ));
        manager
            .start("blog:web")
            .expect("path relatif harus dicari di folder situs");
        manager.stop("blog:web").expect("stop");

        // Skrip yang tidak ada: pesannya harus menyebut tempat yang dicari,
        // bukan menyuruh memasang komponen.
        let mut tanpa = ServiceManager::new(layout.clone());
        tanpa.register(ServiceSpec::new(
            "blog:hilang",
            "hilang (blog)",
            "./tidak-ada.sh",
            situs.clone(),
        ));
        let pesan = tanpa
            .start("blog:hilang")
            .expect_err("skrip yang tidak ada harus ditolak")
            .to_string();
        assert!(pesan.contains("does not exist either"), "{pesan}");
        assert!(
            pesan.contains(&situs.display().to_string()),
            "pesan harus menyebut folder yang dicari: {pesan}"
        );
        assert!(
            !pesan.contains("Components"),
            "sebabnya bukan komponen yang belum terpasang: {pesan}"
        );
    }

    #[test]
    fn nama_yang_tidak_ada_di_path_pesan_menyebut_path_lengkap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(ServiceSpec::new(
            "procfile-hilang",
            "procfile hilang",
            "program-yang-tidak-ada-di-path",
            layout.root(),
        ));
        let pesan = manager
            .start("procfile-hilang")
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("was not found in PATH"), "{pesan}");
        assert!(
            pesan.contains("full path"),
            "pesan harus memberi contoh path lengkap: {pesan}"
        );
        assert!(
            !pesan.contains("Quick Add"),
            "komponen bukan penyebabnya: {pesan}"
        );
    }

    #[test]
    fn start_dan_stop_mengubah_status() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));

        let started = manager.start("uji").expect("start");
        assert!(started.running);
        assert!(started.pid.is_some());

        let stopped = manager.stop("uji").expect("stop");
        assert!(!stopped.running);
        assert!(!manager.is_running("uji"));
    }

    #[test]
    fn start_dua_kali_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));

        manager.start("uji").expect("start pertama");
        // B-09: permintaan kedua tidak menjalankan proses kedua, dan hasilnya
        // dilaporkan sebagai status, bukan galat.
        let second = manager.start("uji").expect("start kedua bukan galat");
        assert!(second.running);
        assert!(
            second.detail.contains("already running"),
            "detail: {}",
            second.detail
        );
        manager.stop_all();
    }

    #[test]
    fn port_bentrok_ditolak_dengan_pid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();

        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout).port(port));
        let result = manager.start("uji");
        match result {
            Err(Error::PortInUse { port: p, .. }) => assert_eq!(p, port),
            other => panic!("harusnya PortInUse, dapat {other:?}"),
        }
        drop(listener);
    }

    #[test]
    fn service_tidak_dikenal_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout);
        assert!(matches!(
            manager.start("missing"),
            Err(Error::UnknownService(_))
        ));
    }

    #[test]
    fn replace_specs_mempertahankan_proses_yang_sedang_jalan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));
        manager.start("uji").expect("start");
        assert!(manager.is_running("uji"));

        // Ini yang dilakukan rebuild_specs() setiap snapshot.
        manager.replace_specs(vec![sleeper("uji", &layout)]);

        assert!(
            manager.is_running("uji"),
            "proses yang sedang berjalan tidak boleh dilupakan saat spec diganti"
        );
        manager.stop_all();
        assert!(!manager.is_running("uji"));
    }

    #[test]
    fn replace_specs_menghentikan_proses_yang_spec_nya_hilang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));
        manager.start("uji").expect("start");
        let pid = manager.running.get("uji").map(|running| running.child.id());

        // Spec hilang (mis. situs terakhir yang memakai versi ini berganti
        // versi): prosesnya harus benar-benar dihentikan, bukan dilupakan.
        let notes = manager.replace_specs(Vec::new());
        assert!(
            notes.iter().any(|note| note.contains("stopped uji")),
            "penghentian harus dicatat: {notes:?}"
        );
        assert!(
            !manager.is_running("uji"),
            "proses harus benar-benar berhenti"
        );
        if let Some(pid) = pid {
            assert!(
                !crate::platform::pid_alive(pid),
                "proses {pid} masih hidup sesudah spec-nya dibuang"
            );
        }
        manager.stop_all();
    }

    #[cfg(unix)]
    #[test]
    fn port_proses_yang_spec_nya_hilang_bisa_diikat_lagi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());

        // Port bebas yang benar-benar dipegang proses lain, seperti php-cgi
        // versi yang tidak dipakai lagi.
        let port = {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("port");
            listener.local_addr().expect("alamat").port()
        };
        let skrip = format!(
            "import socket,time\ns=socket.socket()\ns.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)\ns.bind(('127.0.0.1',{port}))\ns.listen(1)\ntime.sleep(30)"
        );
        // Jalur absolut: ServiceSpec menolak program yang tidak ada di disk.
        let python = ["/usr/bin/python3", "/usr/local/bin/python3", "/bin/python3"]
            .iter()
            .find(|jalur| std::path::Path::new(jalur).is_file())
            .copied()
            .unwrap_or("python3");
        manager.register(
            ServiceSpec::new("php-8.2.20", "PHP 8.2.20", python, layout.root())
                .arg("-c")
                .arg(skrip)
                .port(port)
                .ready_port(port, 10),
        );
        manager.start("php-8.2.20").expect("start");
        assert!(
            crate::ports::is_listening(port),
            "proses uji harus benar-benar memegang port {port}"
        );

        let notes = manager.replace_specs(Vec::new());
        assert!(
            notes.iter().any(|note| note.contains("stopped php-8.2.20")),
            "penghentian harus dicatat: {notes:?}"
        );
        assert!(
            crate::ports::wait_until_free(port, std::time::Duration::from_secs(10)),
            "port {port} harus bebas lagi sesudah prosesnya dihentikan"
        );
        manager.stop_all();
    }

    #[test]
    fn cleanup_orphans_menolak_proses_dengan_nama_berbeda() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));

        let mut child = spawn_sleeper();
        let pid = child.id();
        let record = format!(
            "{{\"pid\":{pid},\"exe\":\"bukan-program-ini.exe\",\"started_at\":0,\"ports\":[]}}"
        );
        std::fs::write(layout.run_dir().join("uji.pid"), record).expect("tulis pid");

        let cleaned = manager.cleanup_orphans();
        assert!(
            cleaned.is_empty(),
            "proses dengan nama lain tidak boleh dibunuh"
        );
        assert!(
            layout.run_dir().join("uji.pid").exists(),
            "berkas PID untuk proses yang masih hidup tidak boleh dihapus"
        );
        assert!(
            child.try_wait().expect("try_wait").is_none(),
            "proses lain harus tetap hidup"
        );
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn cleanup_orphans_membuang_berkas_pid_untuk_proses_yang_sudah_mati() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(sleeper("uji", &layout));

        let mut child = spawn_sleeper();
        let pid = child.id();
        let _ = child.kill();
        let _ = child.wait();

        let pid_path = layout.run_dir().join("uji.pid");
        let record = format!("{{\"pid\":{pid},\"exe\":\"sh\",\"started_at\":0,\"ports\":[]}}");
        std::fs::write(&pid_path, record).expect("tulis pid");

        let cleaned = manager.cleanup_orphans();
        assert!(cleaned.is_empty(), "tidak ada proses hidup yang dibunuh");
        assert!(
            !pid_path.exists(),
            "berkas PID untuk proses yang sudah mati boleh dibuang"
        );
    }

    #[test]
    fn cleanup_orphans_membunuh_proses_yang_cocok() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());

        // Port dipilih lebih dulu, karena proses uji harus benar-benar
        // mendengarkan di port itu. Pembersih menuntut PID yang dicatat
        // adalah pemilik port, bukan sekadar ada sesuatu yang sibuk di sana,
        // jadi proses yang tidak membuka port tidak akan pernah dibersihkan.
        let port = {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
            listener.local_addr().expect("addr").port()
        };

        // Programnya dipanggil langsung, bukan lewat shell: `/bin/sh -c ...`
        // bisa berubah menjadi proses lain karena sh mengeksekusi perintah
        // terakhirnya sendiri. Nama proses itulah yang dibandingkan pembersih.
        let program = program_pendengar_port();
        let mut child = std::process::Command::new(&program)
            .args(argumen_pendengar_port(port))
            .spawn()
            .expect("spawn");
        let pid = child.id();

        // Tunggu sampai prosesnya benar-benar menjalankan programnya dan
        // benar-benar memegang portnya. Sesaat setelah spawn, nama proses
        // masih milik induknya (sebelum exec) dan port belum terbuka, jadi
        // tanpa penantian ini ujinya merah sesekali saja.
        let nama_harapan = nama_pendengar_port();
        let batas = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let nama = crate::platform::process_name(pid).unwrap_or_default();
            let pemilik = crate::ports::port_owner(port);
            if nama.eq_ignore_ascii_case(nama_harapan) && pemilik == Some(pid) {
                break;
            }
            assert!(
                std::time::Instant::now() < batas,
                "proses uji tidak pernah bernama {nama_harapan} dan memegang port {port}, nama terakhir: {nama:?}, pemilik port: {pemilik:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        let spec = ServiceSpec::new("uji", "Uji", program, layout.root()).port(port);
        manager.register(spec);

        // `exe` sengaja bukan jalur absolut: catatan lama seperti ini tidak
        // membuktikan apa pun soal jalur exe, dan uji ini memang menguji
        // syarat nama program + pemilik port.
        let record = format!("{{\"pid\":{pid},\"exe\":\"sh\",\"started_at\":0,\"ports\":[]}}");
        std::fs::write(layout.run_dir().join("uji.pid"), record).expect("tulis pid");

        let cleaned = manager.cleanup_orphans();
        assert_eq!(cleaned.len(), 1, "proses dengan nama yang cocok dihentikan");
        let _ = child.wait();
    }

    /// Program yang membuka port lalu menunggu, tersedia di OS tempat tes jalan.
    #[cfg(unix)]
    fn program_pendengar_port() -> String {
        "python3".to_string()
    }

    #[cfg(windows)]
    fn program_pendengar_port() -> String {
        "powershell.exe".to_string()
    }

    /// Nama proses yang dilaporkan OS untuk program di atas.
    #[cfg(unix)]
    fn nama_pendengar_port() -> &'static str {
        "python3"
    }

    #[cfg(windows)]
    fn nama_pendengar_port() -> &'static str {
        "powershell.exe"
    }

    #[cfg(unix)]
    fn argumen_pendengar_port(port: u16) -> Vec<String> {
        vec![
            "-c".to_string(),
            format!(
                "import socket,time;s=socket.socket();s.bind((\"127.0.0.1\",{port}));s.listen(1);time.sleep(30)"
            ),
        ]
    }

    #[cfg(windows)]
    fn argumen_pendengar_port(port: u16) -> Vec<String> {
        vec![
            "-NoProfile".to_string(),
            "-Command".to_string(),
            format!(
                "$l=[System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback,{port});$l.Start();Start-Sleep -Seconds 30"
            ),
        ]
    }

    #[test]
    fn proses_yang_tidak_mendengarkan_di_portnya_dilaporkan_gagal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());

        // Port yang bebas tetapi tidak akan pernah didengarkan oleh sleeper.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);

        #[cfg(unix)]
        let spec = ServiceSpec::new("uji", "Uji", "/bin/sh", layout.root())
            .arg("-c")
            .arg("sleep 5")
            .ready_port(port, 1);
        #[cfg(windows)]
        let spec = ServiceSpec::new("uji", "Uji", windows_shell(), layout.root())
            .arg("/c")
            .arg("ping -n 6 127.0.0.1 > NUL")
            .ready_port(port, 1);
        manager.register(spec);

        let result = manager.start("uji");
        assert!(result.is_err(), "start tidak boleh melaporkan sukses");
        assert!(!manager.is_running("uji"), "proses gagal harus dibersihkan");
    }

    #[test]
    fn program_hilang_memberi_pesan_jelas() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());
        manager.register(ServiceSpec::new(
            "hantu",
            "Hantu",
            layout.bin().join("missing.exe"),
            layout.root(),
        ));
        let result = manager.start("hantu");
        match result {
            Err(Error::Process(message)) => assert!(message.contains("not found")),
            other => panic!("harusnya Process error, dapat {other:?}"),
        }
    }

    #[test]
    fn proses_yang_stopped_sendiri_terdeteksi_reap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        let mut manager = ServiceManager::new(layout.clone());

        #[cfg(unix)]
        let spec = ServiceSpec::new("cepat", "Cepat", "/bin/sh", layout.root())
            .arg("-c")
            .arg("exit 0");
        #[cfg(windows)]
        let spec = ServiceSpec::new("cepat", "Cepat", windows_shell(), layout.root())
            .arg("/c")
            .arg("exit 0");
        manager.register(spec);

        manager.start("cepat").expect("start");
        // Prosesnya selesai sendiri; yang diuji adalah reap() melaporkannya.
        // Menunggu sekali dengan waktu yang ditebak (400 ms) bergantung pada
        // kecepatan mesin: di mesin yang sibuk prosesnya bisa belum selesai
        // saat reap dipanggil, dan ujinya merah tanpa ada yang salah pada
        // produk. Sekarang reap dipanggil berulang dalam batas waktu.
        let batas = Instant::now() + Duration::from_secs(10);
        let mut stopped: Vec<String> = Vec::new();
        while Instant::now() < batas {
            stopped = manager.reap();
            if stopped.contains(&"cepat".to_string()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            stopped.contains(&"cepat".to_string()),
            "reap harus melaporkan proses yang selesai sendiri: {stopped:?}"
        );
        assert!(!manager.is_running("cepat"));
    }
}
