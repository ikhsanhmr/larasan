// Jembatan Tauri tiruan untuk menjalankan UI Larasan tanpa aplikasi Tauri.
//
// Menyediakan window.__TAURI_INTERNALS__.invoke dengan snapshot tetap (5 service,
// 2 situs, komponen, log, ekstensi, katalog, setup, pembaruan) dan mencatat
// setiap panggilan di window.__CALLS__ supaya bisa diperiksa.
//
// Parameter URL:
//   theme=light|dark|blue   paksa tema pada snapshot
//   fail=1                  snapshot selalu gagal: berkas pengaturan rusak
//   faildata=1              snapshot selalu gagal: folder data tidak bisa diakses
//                           (galat izin, bukan berkas pengaturan)
//   failonce=1              snapshot gagal sekali, lalu berhasil
//   notes=1                 tambahkan dua catatan startup
//   noteslambat=1           catatan startup baru muncul sesudah aksi pertama
//                           (keadaan yang dulu menimpa banner hasil aksi)
//   allpaused=1             semua situs dijeda
//   extfail=1               set_php_extension gagal
//   settingsfail=1          save_settings gagal seperti galat serde
//   nosaveapply=1           jangan pakai pengaturan tersimpan di snapshot berikutnya
//   logfail=1               tail_log gagal
//   mysql=1                 MariaDB menyala (supaya profil "Web klasik" cocok)
//   nobackups=1             manifest backup kosong
//   nolist=1                list_backups tidak ada (menguji panel tanpa daftar)
//   ngroktoken=1            token ngrok sudah tersimpan
//   ngrokup=1               layanan ngrok menyala (tombol Show URL muncul)
//   ngrourl=0               ngrok belum mencetak URL publik
//   hostsempty=1            blok hosts kosong
//   banyak=1                daftar backup berisi berkas kecil dan kosong juga
//   restorefail=1           restore_database gagal karena cadangan pengaman gagal
//   restorenosafety=1       restore_database berhasil tanpa cadangan pengaman yang bisa dipastikan
//   cleanfail=1             clean_postgres_remnants gagal
//   cleannone=1             clean_postgres_remnants tidak menemukan sisa
//   profilefail=1           start_profile melaporkan service yang gagal
//   norun=1                 semua service berhenti (tombol pilih port hidup)
//   startfail=1             start_service gagal (baris service menjelaskan diri)
//   repair=1               start_service melaporkan Apache dipasang ulang dulu
//   nosites=1               www kosong (panduan pertama kali)
//   tls=laravel-app         situs itu sudah punya sertifikat (lencana HTTPS)
//   ports=free              choose_free_ports tidak memindahkan port apa pun
//   portfail=1              choose_free_ports gagal
//   autolaunch=1           settings.autostart_on_launch menyala, MariaDB tetap berhenti
//   notesfail=1            write_site_notes menolak seperti catatan lebih dari 1 MB
//   emptyfiles=1           list_site_files mengembalikan folder kosong
//   phpproblem=1           laravel-app membawa php_masalah terisi
//   phpnull=1              semua situs membawa php_masalah: null secara eksplisit
//   pmafail=1              open_phpmyadmin menolak karena belum terpasang
//   composerfail=1         composer_run menolak karena composer belum terpasang
//   composerjson=1         composer_run menolak karena tidak ada composer.json
//   composerbad=1          composer_run selesai dengan exit code 2
//   composernote=0         catatan skrip Composer gagal ditulis (note_written false)
//   backupfail=1           backup_now gagal dengan kalimat yang dikirim backend
//   pmadbfail=1            open_phpmyadmin menolak karena MariaDB berhenti
//   noprocfile=1           list_site_services mengembalikan daftar kosong
//   procfail=1             start_site_service melaporkan kegagalan
//   stopprofilefail=1      stop_profile menolak
//   defaults=1             can_start_with_defaults mengizinkan pemulihan
//   defaultsmissing=1      perintah can_start_with_defaults tidak ada di backend
//   openpathfail=1         open_path menolak (folder tidak bisa dibuka)
//   backupfail=1           backup_now gagal seperti mysqldump yang tidak bisa menyambung
//   quicklambat=<ms>       quick_app ditahan selama itu (menguji keadaan Working... dan detiknya)
//   quickfail=1            quick_app gagal seperti composer create-project yang gagal
//   noready=1              database bawaan belum dibuat (ready: false)
//   defaultsrefuse=1       start_with_defaults ditolak karena state dari versi lebih baru
//   defaultsmovefail=1     start_with_defaults memindahkan state lalu gagal membuka
//   portmove=<port>         port HTTP baru setelah choose_free_ports (default 8889)
//   stopall=sebagian        stop_all berhenti sebagian: mysql tetap menyala
//   detail=<teks>           keterangan satu layanan (php) diisi teks itu;
//                           detail= (kosong) mengosongkan semua keterangan
//   portaktif=beda          port Apache di konfigurasi (8081) berbeda dari
//                           pengaturan (80)
//   portaktif=unknown       konfigurasi Apache dan vhost situs tidak terbaca:
//                           UI harus menulis unknown beserta berkas yang dicoba

(function () {
  // PARAMS dibaca sebelum SNAPSHOT: beberapa keadaan snapshot bergantung
  // pada parameter URL.
  const PARAMS = new URLSearchParams(location.search);
  // Untuk noteslambat=1: catatan startup baru dikirim sesudah aksi pertama,
  // persis seperti keadaan yang dulu menghapus banner hasil aksi.
  let aksiSudahJalan = false;
  const catatAksi = () => {
    aksiSudahJalan = true;
  };
  const sudahAdaAksi = () => aksiSudahJalan;
  const SNAPSHOT = {
    root: "C:\\laragon",
    elevated: false,
    hosts_path: "C:\\Windows\\System32\\drivers\\etc\\hosts",
    notes: [],
    // Medan Snapshot yang sebelumnya tidak pernah dikirim mock, padahal backend
    // mengirimnya: tanpa ini, keadaan hosts hanya-baca, peringatan OneDrive,
    // peringatan lokasi, dan migrasi folder data yang gagal tidak pernah bisa
    // dirender.
    www_path: "C:\\laragon\\www",
    hosts_hanya_baca: PARAMS.get("hostsreadonly") === "1",
    peringatan_onedrive: PARAMS.get("onedrive") === "1"
      ? "Your projects are stored in C:\\Users\\Muhammad Ikhsan\\Documents\\laragon, inside OneDrive. Everything there is uploaded to the cloud, including .env files with database passwords. Larasan does not move anything by itself: keep Documents, or choose another folder for projects."
      : null,
    peringatan_lokasi: null,
    migrasi_gagal: PARAMS.get("migrasigagal") === "1"
      ? "Access is denied. (os error 5) while moving C:\\Users\\Muhammad Ikhsan\\Documents\\laragon\\data to D:\\Larasan\\data: the destination folder is open in another program"
      : null,
    folder_data_lama: PARAMS.get("migrasigagal") === "1" ? "C:\\Users\\Muhammad Ikhsan\\Documents\\laragon\\data" : null,
    folder_data_baru: PARAMS.get("migrasigagal") === "1" ? "D:\\Larasan\\data" : null,
    settings: {
      tld: "test", http_port: 80, https_port: 443, mysql_port: 3306,
      php_fastcgi_port: 9000, web_server: PARAMS.get("web") === "nginx" ? "nginx" : "apache",
      hosts_path: null, backup_keep: 7, backup_interval_hours: 6, autostart_on_launch: false,
      system_php_dir: null, theme: "light", auto_download_updates: true
    },
    // port_aktif: port yang dibaca backend dari konfigurasi yang dipakai,
    // bukan angka pengaturan. Port yang tidak terbaca dikirim sebagai daftar
    // kosong beserta berkas yang dicoba.
    // Daftar layanan mengikuti kontrak backend, bukan keadaan karangan.
    // rebuild_specs hanya membuat spec untuk layanan yang programnya ada,
    // hanya web server yang sedang dipilih yang punya baris, dan ngrok hanya
    // punya spec kalau tokennya sudah tersimpan. Layanan yang tidak memenuhi
    // syarat itu TIDAK punya baris sama sekali - itulah keadaan yang harus
    // diukur, bukan baris "not installed" yang tidak pernah dikirim backend.
    services: (() => {
      const web = PARAMS.get("web") === "nginx" ? "nginx" : "apache";
      const nginxTerpasang = PARAMS.get("nginxada") === "1";
      const baris = [];
      if (web === "apache") {
        baris.push({
          id: "apache", display: "Apache", running: true, pid: 4412, ports: [80, 443],
          uptime_secs: 930, detail: "running", installed: true,
          port_aktif: PARAMS.get("portaktif") === "unknown"
            ? { ports: [], berkas: ["C:\\larasan\\etc\\apache\\httpd.conf"], galat: "httpd.conf could not be read: access is denied" }
            : PARAMS.get("portaktif") === "beda"
              ? { ports: [8081, 443], berkas: ["C:\\larasan\\etc\\apache\\httpd.conf"], galat: null }
              : { ports: [80, 443], berkas: ["C:\\larasan\\etc\\apache\\httpd.conf"], galat: null }
        });
      } else if (nginxTerpasang) {
        baris.push({
          id: "nginx", display: "Nginx", running: true, pid: 4418, ports: [80, 443],
          uptime_secs: 930, detail: "running", installed: true,
          port_aktif: { ports: [80, 443], berkas: ["C:\\larasan\\etc\\nginx\\nginx.conf"], galat: null }
        });
      } else {
        // Web server terpilih yang programnya belum ada tetap punya baris,
        // dengan kalimat apa yang kurang - bukan baris yang hilang.
        baris.push({
          id: "nginx", display: "Nginx", running: false, pid: null, ports: [],
          uptime_secs: null, installed: false,
          detail: "Nginx is not installed, so the web server cannot start yet"
        });
      }
      baris.push({
        id: "php", display: "PHP", running: true, pid: 4480, ports: [9000],
        uptime_secs: 930, detail: "running", installed: true,
        port_aktif: { ports: [9000], berkas: ["C:\\larasan\\bin\\php\\8.3.14\\php-cgi.exe -b (the command Larasan starts it with)"], galat: null }
      });
      baris.push({
        id: "mysql", display: "MariaDB", running: false, pid: null, ports: [3306],
        uptime_secs: null, detail: "stopped", installed: true,
        port_aktif: { ports: [3306], berkas: ["C:\\larasan\\etc\\mysql\\my.ini"], galat: null }
      });
      baris.push({
        id: "postgres", display: "PostgreSQL", running: false, pid: null, ports: [5433],
        uptime_secs: null, detail: "stopped", installed: true,
        port_aktif: PARAMS.get("pgport") === "unknown"
          ? { ports: [], berkas: ["C:\\larasan\\data\\pgdata\\postgresql.conf"], galat: "postgresql.conf could not be read: access is denied" }
          : { ports: [5433], berkas: ["C:\\larasan\\data\\pgdata\\postgresql.conf"], galat: null }
      });
      // ngrok: spec hanya ada kalau tokennya tersimpan (engine memeriksa
      // ngrok::has_token sebelum menambah spec). Tanpa token tidak ada baris.
      // ngrok selalu punya baris: baris itulah satu-satunya jalan menyimpan
      // token, jadi tanpa baris fiturnya tidak bisa dipakai sama sekali.
      baris.push({
        id: "ngrok", display: "ngrok", running: PARAMS.get("ngrokup") === "1", pid: null,
        ports: [], uptime_secs: null,
        installed: PARAMS.get("ngrokada") === "1",
        detail: PARAMS.get("ngrokada") === "1"
          ? (PARAMS.get("ngrokup") === "1" ? "running, log at C:\\larasan\\logs\\ngrok.log" : "stopped")
          : "ngrok is not installed, so the tunnel cannot start yet"
      });
      return baris;
    })(),
    sites: [
      {
        name: "laravel-app", url: "http://laravel-app.test", root: "C:\\laragon\\www\\laravel-app",
        paused: false, tls: PARAMS.get("tlsmasalah") === "1", php: true,
        // Medan SiteView yang juga tidak pernah dikirim mock.
        php_version: "8.3.14",
        tls_masalah: PARAMS.get("tlsmasalah") === "1"
          ? "The certificate for laravel-app.test is missing, so HTTPS does not work for this site. Turn HTTPS off, or press Enable HTTPS again."
          : null,
        document_root: PARAMS.get("docroot") === "1" ? "public" : null,
        document_root_path: PARAMS.get("docroot") === "1" ? "C:\\laragon\\www\\laravel-app\\public" : null,
        butuh_htaccess: PARAMS.get("docroot") === "1",
        port: PARAMS.get("portaktif") === "unknown"
          ? { ports: [], berkas: ["C:\\larasan\\etc\\vhosts\\apache-laravel-app.conf"], galat: "apache-laravel-app.conf could not be read: the file does not exist" }
          : PARAMS.get("portaktif") === "beda"
            ? { ports: [8081], berkas: ["C:\\larasan\\etc\\vhosts\\apache-laravel-app.conf"], galat: null }
            : { ports: [80], berkas: ["C:\\larasan\\etc\\vhosts\\apache-laravel-app.conf"], galat: null },
        port_php: { ports: [9000], berkas: ["C:\\larasan\\etc\\vhosts\\apache-laravel-app.conf"], galat: null }
      },
      {
        name: "blog", url: "http://blog.test", root: "C:\\laragon\\www\\blog",
        paused: true, tls: false, php: true,
        port: { ports: [], berkas: ["C:\\larasan\\etc\\vhosts\\apache-blog.conf"], galat: "blog is paused, so its virtual host is commented out" },
        port_php: { ports: [], berkas: ["C:\\larasan\\etc\\vhosts\\apache-blog.conf"], galat: "blog is paused, so its virtual host is commented out" }
      }
    ],
    backup_terakhir_detik: PARAMS.get("backuppernah") === "1" ? 1766000000 : null,
    backup_gagal_terakhir: PARAMS.get("backupgagal") === "1"
      ? "mysqldump could not read the database (exit status: 2)"
      : null,
    databases: [
      { engine: "postgres", host: "127.0.0.1", port: 5433, database: "larasan", user: "larasan", password_path: "C:\\larasan\\data\\secrets\\postgres-app-password.txt", ready: PARAMS.get("pgready") === "1" },
      { engine: "mysql", host: "127.0.0.1", port: 3306, database: "larasan", user: "larasan", password_path: "C:\\larasan\\data\\secrets\\mysql-app-password.txt", ready: true }
    ],
    components: [
      { id: "apache", display: "Apache", installed: ["2.4.62"], active: "2.4.62" },
      {
        id: "nginx", display: "Nginx",
        installed: PARAMS.get("nginxada") === "1" ? ["1.27.3"] : [],
        active: PARAMS.get("nginxada") === "1" ? "1.27.3" : null
      },
      {
        id: "php",
        display: "PHP",
        // Dua versi terpasang: pengalih versi PHP per situs hanya bisa diuji
        // kalau ada versi lain untuk dipilih.
        installed: ["8.3.14", "8.2.27"],
        active: "8.3.14",
        // Checksum yang ditanam di aplikasi untuk PHP 8.3.14: UI harus mengisi
        // kolom checksum dari nilai ini supaya Repair cukup satu klik.
        repair_checksum: "4377fb0c1a7f0e2d9c5b1a3e6f8091b2c3d4e5f60718293a4b5c6d7e8f901234"
      },
      { id: "mariadb", display: "MariaDB", installed: ["11.4.4"], active: "11.4.4" },
      { id: "ngrok", display: "ngrok", installed: [], active: null }
    ]
  };

  // Lima profil bawaan engine (crates/larasan-core/src/profiles.rs). UI tidak
  // mengubah definisi ini, hanya menampilkannya.
  const PROFILES = [
    { bawaan: true, name: "Web klasik", description: "Apache, PHP, MySQL", services: ["apache", "php", "mysql"], web_server: "apache", php_version: "8.3.14" },
    { bawaan: true, name: "Web modern", description: "Nginx, PHP", services: ["nginx", "php"], web_server: "nginx", php_version: "8.3.14" },
    { name: "Node", description: "Nginx sebagai proxy, Node.js", services: ["nginx", "node"], web_server: "nginx", php_version: null },
    { name: "Python", description: "Nginx sebagai proxy, Python", services: ["nginx", "python"], web_server: "nginx", php_version: null },
    { bawaan: true, name: "Minimal", description: "MySQL saja", services: ["mysql"], web_server: null, php_version: null }
  ];

  // Backup yang dibuat selama sesi ini, ditambahkan ke manifest seperti backend.
  let BARU_DIBUAT = null;
  // Isi manifest backup Larasan (file, engine, database, created_at).
  const BACKUPS = [
    { file: "mysql-blog-1700000100.sql", path: "C:\\larasan\\data\\backups\\mysql-blog-1700000100.sql", engine: "mysql", database: "blog", created_at: 1700000100, byte_size: 2097152 },
    // Berkasnya sudah dihapus: backend tetap mendaftarkannya dengan byte_size 0.
    { file: "mysql-blog-1699990000.sql", path: "C:\\larasan\\data\\backups\\mysql-blog-1699990000.sql", engine: "mysql", database: "blog", created_at: 1699990000, byte_size: 0 }
  ];

  // ?banyak=1 menambah backup kecil dan kosong: ukurannya harus terbaca apa
  // adanya, bukan dibulatkan jadi "0.0 MB".
  const BACKUPS_BANYAK = [
    ...BACKUPS,
    { file: "mysql-kecil-1700000150.sql", path: "C:\\larasan\\data\\backups\\mysql-kecil-1700000150.sql", engine: "mysql", database: "kecil", created_at: 1700000150, byte_size: 512 },
    { file: "mysql-kosong-1700000050.sql", path: "C:\\larasan\\data\\backups\\mysql-kosong-1700000050.sql", engine: "mysql", database: "kosong", created_at: 1700000050, byte_size: 0 }
  ];

  // ?sync=reloaded|notrunning|notinstalled|unchanged|nginx|skipped|legacy|fail memilih bentuk
  // SyncReport yang dikembalikan sync_sites dan set_site_paused.
  const SYNC = PARAMS.get("sync") || "reloaded";
  const syncReport = () => {
    if (SYNC === "fail") throw "could not write C:\\laragon\\etc\\apache2\\sites\\shop.conf: access is denied";
    if (SYNC === "notrunning") return { sites: [], files_written: 3, hosts_changed: false, skipped_folders: [], reloaded: null, reload_skipped: "not-running" };
    if (SYNC === "notinstalled") return { sites: [], files_written: 3, hosts_changed: false, skipped_folders: [], reloaded: null, reload_skipped: "not-installed" };
    if (SYNC === "unchanged") return { sites: [], files_written: 3, hosts_changed: false, skipped_folders: [], reloaded: null, reload_skipped: "unchanged" };
    if (SYNC === "nginx") return { sites: [], files_written: 3, hosts_changed: true, skipped_folders: [], reloaded: "nginx", reload_skipped: null };
    if (SYNC === "skipped") return { sites: [], files_written: 3, hosts_changed: true, skipped_folders: ["shop"], reloaded: "apache", reload_skipped: null };
    if (SYNC === "legacy") return { sites: [], files_written: 3, hosts_changed: false };
    return { sites: [], files_written: 3, hosts_changed: true, skipped_folders: [], reloaded: "apache", reload_skipped: null };
  };
  // snapshotfail=1 adalah nama yang diminta untuk memicu layar galat snapshot;
  // fail=1 sudah ada sebelumnya dan tetap berlaku.
  let PHPSWITCHED = false;
  const FAIL = PARAMS.get("fail") === "1" || PARAMS.get("snapshotfail") === "1";
  const FAILDATA = PARAMS.get("faildata") === "1";
  const FAILONCE = PARAMS.get("failonce") === "1";
  const SAVEAPPLY = PARAMS.get("nosaveapply") !== "1"; // snapshot memakai pengaturan yang terakhir disimpan
  const LOGFAIL = PARAMS.get("logfail") === "1";
  const MYSQL = PARAMS.get("mysql") === "1";
  const NOBACKUPS = PARAMS.get("nobackups") === "1";
  const NOLIST = PARAMS.get("nolist") === "1";
  // Keadaan token ngrok selama sesi: hanya keadaan, tokennya tidak disimpan.
  let NGROK_TOKEN = PARAMS.get("ngroktoken") === "1";
  const RESTOREFAIL = PARAMS.get("restorefail") === "1";
  const PROFILEFAIL = PARAMS.get("profilefail") === "1";
  // Situs yang sudah punya sertifikat dari make_cert.
  const TLS = new Set();
  // Port yang sudah dipindahkan choose_free_ports pada sesi ini.
  let HTTP_PORT = null;
  let NOTES_TEXT = "";
  // Keadaan proses Procfile tiruan: web menyala, worker berhenti.
  const PROC_RUNNING = { web: true, worker: false };
  let SAVED = null;
  let SNAP_CALLS = 0;
  let SNAP_MATI = 0;
  // Jeda singkat supaya keadaan "sedang bekerja" pada tombol bisa diperiksa.
  const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

  window.__CALLS__ = [];
  // Harness tidak punya izin clipboard, jadi tulisannya dicatat di sini supaya
  // pemeriksaan bisa melihat apa yang benar-benar disalin pengguna.
  window.__COPIED__ = [];
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (text) => {
        window.__COPIED__.push(text);
      },
    },
  });
  window.__TAURI_INTERNALS__ = {
    invoke: async (cmd, args) => {
      window.__CALLS__.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
      if (cmd === "snapshot") {
        // snapshotsetelahphp=1: sesudah set_site_php dipanggil, snapshot
        // berikutnya gagal. Panel situs lalu TIDAK dibangun ulang, sehingga
        // yang terlihat adalah pembaruan langsung dari pengendali perubahan -
        // jalur tempat kepala kartu dulu tertinggal di versi global.
        if (PARAMS.get("snapshotsetelahphp") === "1" && PHPSWITCHED) {
          throw "Larasan could not refresh after switching PHP (uji jalur tanpa pembangunan ulang)";
        }
        if (FAILONCE && SNAP_CALLS++ === 0) throw "Larasan could not open C:\\laragon: data/state.json is unreadable (invalid JSON at line 12)";
        if (FAIL) throw "Larasan could not open C:\\laragon: data/state.json is unreadable (invalid JSON at line 12)";
        if (FAILDATA) throw "Larasan could not open C:\\laragon: failed to access C:\\laragon\\data: Access is denied (os error 5)";
        const snap = JSON.parse(JSON.stringify(SNAPSHOT));
        if (SAVEAPPLY && SAVED) snap.settings = JSON.parse(JSON.stringify(SAVED));
        const theme = PARAMS.get("theme");
        if (theme) snap.settings.theme = theme;
        if (MYSQL) snap.services = snap.services.map((s) => s.id === "mysql" ? { ...s, running: true, pid: 4510, detail: "running" } : s);
        // phpmaticheck=1: PHP baru dimatikan setelah pemeriksaan menyalakan
        // window.__MATIKAN_PHP__, seperti layanan yang berhenti di belakang
        // panel situs yang sedang terbuka. Backend menghitung php_masalah per
        // situs, jadi keduanya ikut berubah.
        if (PARAMS.get("phpmaticheck") === "1" && window.__MATIKAN_PHP__ === true) {
          snap.services = snap.services.map((svc) => svc.id === "php" ? { ...svc, running: false, pid: null, detail: "stopped" } : svc);
          snap.sites = snap.sites.map((site) => ({ ...site, php_masalah: "PHP is stopped, so this site does not run. Start PHP from the Services list." }));
        }
        // matiberikut=1: MariaDB mati pada snapshot KEDUA dan sesudahnya, seperti
        // layanan yang berhenti di belakang panel yang sedang terbuka (C23).
        if (PARAMS.get("matiberikut") === "1") {
          if (SNAP_MATI++ > 0) {
            snap.services = snap.services.map((s) => s.id === "mysql" ? { ...s, running: false, pid: null, detail: "stopped" } : s);
          }
        }
        if (PARAMS.get("norun") === "1") snap.services = snap.services.map((s) => ({ ...s, running: false, pid: null, uptime_secs: null }));
        // Keterangan per layanan seperti yang dikirim backend: satu baris siap
        // tampil yang menjelaskan keadaan layanan itu.
        if (PARAMS.has("detail")) {
          const teks = PARAMS.get("detail") ?? "";
          snap.services = snap.services.map((s) =>
            teks === "" ? { ...s, detail: "" } : s.id === "php" ? { ...s, detail: teks } : s
          );
        }
        if (PARAMS.get("autolaunch") === "1") snap.settings.autostart_on_launch = true;
        if (HTTP_PORT !== null) snap.settings.http_port = HTTP_PORT;
        if (PARAMS.get("noready") === "1") snap.databases = snap.databases.map((item) => ({ ...item, ready: false }));
        if (PARAMS.get("nosites") === "1") snap.sites = [];
        // programhilang=1: folder versi ada di disk tetapi berkas programnya
        // tidak (pemasangan terputus). Komponen tidak "Installed", layanan
        // kosong, dan bilah status menyebut keadaan sebenarnya.
        if (PARAMS.get("programhilang") === "1") {
          snap.sites = [];
          snap.services = [];
          const versi = { apache: "2.4.72", php: "8.4.29", mariadb: "11.4.4" };
          snap.components = snap.components.map((item) =>
            Object.prototype.hasOwnProperty.call(versi, item.id)
              ? { ...item, installed: [], tanpa_program: [versi[item.id]], active: null }
              : item,
          );
          snap.notes = [
            "apache 2.4.72 is on disk, but bin/httpd.exe was not found in that folder, so the web server cannot start yet",
            "PHP 8.4.29 is on disk, but php-cgi.exe was not found in that folder",
            "MariaDB 11.4.4 is on disk, but bin/mysqld.exe was not found in that folder",
          ];
        }
        // migrasigagal=1: pemindahan folder data gagal, layar kegagalan tampil.
        if (PARAMS.get("migrasigagal") === "1") {
          snap.migrasi_gagal =
            "Access is denied. (os error 5) while moving C:\\Users\\Muhammad Ikhsan\\Documents\\laragon\\data to D:\\Larasan\\data: the destination folder is open in another program";
          snap.folder_data_lama = "C:\\Users\\Muhammad Ikhsan\\Documents\\laragon\\data";
          snap.folder_data_baru = "D:\\Larasan\\data";
        }
        const tlsParam = PARAMS.get("tls");
        if (tlsParam) {
          for (const name of tlsParam.split(",")) TLS.add(name.trim());
        }
        snap.sites = snap.sites.map((s) => TLS.has(s.name) ? { ...s, tls: true, url: s.url.replace(/^http:/, "https:") } : s);
        if (PARAMS.get("allpaused") === "1") snap.sites = snap.sites.map((s) => ({ ...s, paused: true }));
        // sites=12: daftar situs panjang, untuk menguji letak blok Services.
        if (PARAMS.get("sites") === "12") {
          const dasar = snap.sites[0];
          snap.sites = Array.from({ length: 12 }, (_, i) => ({
            ...dasar,
            name: "situs-" + String(i + 1).padStart(2, "0"),
            folder: "www/situs-" + String(i + 1).padStart(2, "0"),
            url: "situs-" + String(i + 1).padStart(2, "0") + ".test",
          }));
        }
        // Backend tahap kedua mengirim php_masalah per situs. Bawaannya field
        // itu tidak ada sama sekali, seperti backend yang belum mengirimnya.
        if (PARAMS.get("phpnull") === "1") snap.sites = snap.sites.map((s) => ({ ...s, php_masalah: null }));
        if (PARAMS.get("phpproblem") === "1") {
          snap.sites = snap.sites.map((s) =>
            s.name === "laravel-app"
              ? { ...s, php_masalah: "PHP 8.3 untuk situs ini tidak bisa dinyalakan: port 9000 sudah dipakai program lain, jadi situs ini belum bisa dibuka." }
              : s
          );
        }
        if (PARAMS.get("notes") === "1" || (PARAMS.get("noteslambat") === "1" && sudahAdaAksi())) {
          snap.notes = [
            "stopped a leftover process from a previous session: apache (pid 8812)",
            "stopped a leftover process from a previous session: php-cgi (pid 8830)"
          ];
        }
        return snap;
      }
      // konflik=1: salinan Larasan lain memakai folder data yang sama.
      if (cmd === "instance_conflict") {
        if (PARAMS.get("konflik") === "1") {
          return {
            pid: 4321,
            exe: "C:\\Larasan\\Larasan.exe",
            data: "C:\\Users\\Muhammad Ikhsan\\AppData\\Larasan",
          };
        }
        return null;
      }
      if (cmd === "service_status") {
        if (PARAMS.get("norun") === "1") {
          return SNAPSHOT.services.map((s) => ({ ...s, running: false, pid: null, uptime_secs: null }));
        }
        return SNAPSHOT.services;
      }
      if (cmd === "repair_component") {
        // Backend mengembalikan kalimat hasilnya, dan UI menampilkannya apa
        // adanya: "dipasang ulang" atau "sudah lengkap".
        return args.id + " " + args.version + " was reinstalled from a verified download, so its folder has the package's files again.";
      }
      if (cmd === "sync_sites") {
        catatAksi();
        return syncReport();
      }
      if (cmd === "set_site_paused") return syncReport();
      if (cmd === "tail_log") {
        if (LOGFAIL) throw "could not read C:\\laragon\\logs\\apache.log: access is denied";
        // Log proses Procfile: yang ditulis proses itu, bukan log Apache.
        if (String(args.service || "").includes(":")) {
          return ["Larasan dev server listening on http://127.0.0.1:8081", "GET / 200 4ms"];
        }
        // C2: berkas biner ditolak backend dengan pesan yang bisa dibaca.
        if (PARAMS.get("logbiner") === "1") {
          throw "C:\\laragon\\logs\\apache.log is not a text log: it contains binary data, so Larasan will not show it. Open it with the program that wrote it.";
        }
        // C1: satu baris panjang yang sudah dipotong backend, ditandai.
        if (PARAMS.get("logcut") === "1") {
          return [
            "[Wed Dec 18 17:40:02.113 2026] [mpm_winnt:notice] baris biasa yang utuh",
            "yyyy ... [line cut: 2000 of 91234 characters shown]"
          ];
        }
        return [
          "[Wed Dec 18 17:40:02.113 2026] [mpm_winnt:notice] [pid 4412:tid 712] AH00455: Apache/2.4.62 (Win64) configured -- resuming normal operations",
          "[Wed Dec 18 17:40:02.114 2026] [core:notice] [pid 4412:tid 712] AH00094: Command line: 'httpd.exe -f C:/laragon/etc/apache2/httpd.conf'"
        ];
      }
      if (cmd === "php_extensions") return [
        { name: "curl", enabled: true }, { name: "gd", enabled: true },
        { name: "intl", enabled: false }, { name: "mbstring", enabled: true }
      ];
      if (cmd === "read_php_ini") return "; php.ini for Larasan\nmemory_limit = 512M\n";
      if (cmd === "catalog_templates") return [
        { id: "apache", display: "Apache", homepage: "https://www.apachelounge.com", url_template: "https://x/{v}.zip", checksum_url_template: null, notes: "" },
        { id: "php", display: "PHP", homepage: "https://windows.php.net", url_template: "https://x/{v}.zip", checksum_url_template: "https://x/{v}.sha256", notes: "" },
        { id: "node", display: "Node.js", homepage: "https://nodejs.org", url_template: "https://nodejs.org/dist/v{v}/node-v{v}-win-x64.zip", checksum_url_template: "https://nodejs.org/dist/v{v}/SHASUMS256.txt", notes: "" },
        { id: "python", display: "Python (embeddable)", homepage: "https://www.python.org", url_template: "https://www.python.org/ftp/python/{v}/python-{v}-embed-amd64.zip", checksum_url_template: null, notes: "" },
        { id: "phpmyadmin", display: "phpMyAdmin", homepage: "https://www.phpmyadmin.net/downloads/", url_template: "https://files.phpmyadmin.net/phpMyAdmin/{v}/phpMyAdmin-{v}-all-languages.zip", checksum_url_template: "https://files.phpmyadmin.net/phpMyAdmin/{v}/phpMyAdmin-{v}-all-languages.zip.sha256", notes: "" },
        { id: "composer", display: "Composer", homepage: "https://getcomposer.org/download/", url_template: "https://getcomposer.org/download/{v}/composer.phar", checksum_url_template: "https://getcomposer.org/download/{v}/composer.phar.sha256sum", notes: "Official composer.phar, checksum from getcomposer.org." }
      ];
      if (cmd === "runtime_versions") {
        if (args.id === "node") {
          return [
            { versi: "22.11.0", url: "https://nodejs.org/dist/v22.11.0/node-v22.11.0-win-x64.zip", checksum_url: "https://nodejs.org/dist/v22.11.0/SHASUMS256.txt", catatan: null },
            { versi: "20.18.1", url: "https://nodejs.org/dist/v20.18.1/node-v20.18.1-win-x64.zip", checksum_url: "https://nodejs.org/dist/v20.18.1/SHASUMS256.txt", catatan: null }
          ];
        }
        if (args.id === "python") {
          return [
            { versi: "3.13.1", url: "https://www.python.org/ftp/python/3.13.1/python-3.13.1-embed-amd64.zip", checksum_url: null, catatan: "python.org publishes no checksum file for the embeddable package, so paste its SHA256 before installing. The package has no pip." }
          ];
        }
        return [];
      }
      // getcomposer.org/versions: stable dulu, preview di bawahnya walaupun
      // nomor versinya lebih tinggi.
      if (cmd === "composer_versions") return [
        { versi: "2.8.4", url: "https://getcomposer.org/download/2.8.4/composer.phar", checksum_url: "https://getcomposer.org/download/2.8.4/composer.phar.sha256sum", saluran: "stable", catatan: "Needs PHP 7.2.5 or newer." },
        { versi: "2.7.9", url: "https://getcomposer.org/download/2.7.9/composer.phar", checksum_url: "https://getcomposer.org/download/2.7.9/composer.phar.sha256sum", saluran: "stable", catatan: "Needs PHP 7.2.5 or newer." },
        { versi: "2.9.0-RC1", url: "https://getcomposer.org/download/2.9.0-RC1/composer.phar", checksum_url: "https://getcomposer.org/download/2.9.0-RC1/composer.phar.sha256sum", saluran: "preview", catatan: "Preview channel: this is not the stable release. Needs PHP 7.2.5 or newer." }
      ];
      if (cmd === "phpmyadmin_versions") return [
        { versi: "5.2.3", url: "https://files.phpmyadmin.net/phpMyAdmin/5.2.3/phpMyAdmin-5.2.3-all-languages.zip", checksum_url: "https://files.phpmyadmin.net/phpMyAdmin/5.2.3/phpMyAdmin-5.2.3-all-languages.zip.sha256", catatan: null },
        { versi: "5.2.2", url: "https://files.phpmyadmin.net/phpMyAdmin/5.2.2/phpMyAdmin-5.2.2-all-languages.zip", checksum_url: "https://files.phpmyadmin.net/phpMyAdmin/5.2.2/phpMyAdmin-5.2.2-all-languages.zip.sha256", catatan: null },
        { versi: "5.2.0-rc1", url: "https://files.phpmyadmin.net/phpMyAdmin/5.2.0-rc1/phpMyAdmin-5.2.0-rc1-all-languages.zip", checksum_url: "https://files.phpmyadmin.net/phpMyAdmin/5.2.0-rc1/phpMyAdmin-5.2.0-rc1-all-languages.zip.sha256", catatan: "Pre-release: this is not the stable release." }
      ];
      if (cmd === "composer_terpasang") {
        return PARAMS.get("composerbelum") === "1" ? null : "2.8.4";
      }
      if (cmd === "setup_plan") return {
        missing: ["apache", "mariadb"],
        items: [
          { id: "apache", display: "Apache", version: "2.4.62", url: "u", checksum: "c", checksum_source: "vendor" },
          { id: "php", display: "PHP", version: "8.3.14", url: "u", checksum: "c", checksum_source: "vendor" },
          { id: "mariadb", display: "MariaDB", version: "11.4.4", url: "u", checksum: "c", checksum_source: "vendor" }
        ],
        system_php: "C:\\php83",
        error: null
      };
      if (cmd === "setup_progress") return { running: false, component: "", stage: "", downloaded: 0, total: null, finished: [], error: null };
      if (cmd === "check_update") {
        // Nomor versi tidak dikarang: versi sekarang diambil dari aplikasi
        // sendiri, dan versi "baru" adalah satu tambahan patch di atasnya.
        const versiKini = window.__APP_VERSION__;
        if (!versiKini) {
          throw new Error("mock Tauri: versi aplikasi tidak tersedia untuk check_update");
        }
        const bagian = versiKini.split(".").map((angka) => Number(angka));
        const versiBaru = bagian[0] + "." + bagian[1] + "." + (bagian[2] + 1);
        return {
          available: true,
          current_version: versiKini,
          version: versiBaru,
          notes: "Fixed the port handling on non standard ports."
        };
      }
      if (cmd === "update_status") {
        if (PARAMS.get("updateready") === "1") {
          return { stage: "ready", version: "0.1.4", notes: null, downloaded: 3145728, total: 3145728, error: null, ready: true, hold: null };
        }
        return { stage: "idle", version: null, notes: null, downloaded: 0, total: null, error: null, ready: false, hold: null };
      }
      if (cmd === "download_update") return null;
      if (cmd === "set_unsaved_input") return null;
      if (cmd === "quick_app") {
        // Perintah ini bisa lama di backend (Laravel memakai Composer), jadi
        // harness perlu bisa menahannya untuk memeriksa keadaan "Working...".
        const tahan = Number(PARAMS.get("quicklambat") || "0");
        if (tahan > 0) await delay(tahan);
        if (PARAMS.get("quickfail") === "1") throw "composer create-project failed (exit 1). The full output is in C:\\larasan\\logs\\laravel.log";
        return {
          name: args.name,
          dir: "C:\\laragon\\www\\" + args.name,
          files: [],
          commands: [],
          download: null,
          notes: args.kind === "laravel"
            ? ["Laravel is downloaded through Composer, so it needs an internet connection."]
            : ["The blank project is created without an internet connection."],
        };
      }
      if (cmd === "backup_now") {
        if (PARAMS.get("backupfail") === "1") {
          // Kalimat yang sama persis dengan yang dihasilkan
          // crates/larasan-core/src/backup.rs (pesan_gagal_dump), termasuk
          // awalan galat prosesnya.
          throw "Backup of database " + args.database +
            " failed: mysqldump could not read the database (exit status: 2). The exact message from mysqldump was saved to C:\\larasan\\logs\\backup.log.";
        }
        // Mesin yang diminta ikut tercatat: dump PostgreSQL dan MySQL
        // berbeda, dan panel harus bisa menyebut yang mana yang ditulis.
        const mesin = args.engine === "postgres" ? "postgres" : "mysql";
        BARU_DIBUAT = {
          file: `${mesin}-2026-12-18.sql`,
          engine: mesin,
          database: args.database,
          created_at: 1700000200,
          byte_size: 1048576,
        };
        return `C:\\laragon\\data\\backups\\${mesin}-2026-12-18.sql`;
      }
      if (cmd === "profiles") return PROFILES;
      if (cmd === "composer_run") {
        if (PARAMS.get("composerfail") === "1") throw "Composer is not installed. Install it from Tools > Components... first.";
        if (PARAMS.get("composerjson") === "1") throw "C:\\laragon\\www\\laravel-app has no composer.json, so there is nothing to " + args.action;
        if (PARAMS.get("composerbad") === "1") {
          return { site: args.name, action: args.action, success: false, exit_code: 2, log_path: "C:\\larasan\\logs\\laravel-app.log", note_written: true };
        }
        return { site: args.name, action: args.action, success: true, exit_code: 0, log_path: "C:\\larasan\\logs\\laravel-app.log", note_written: PARAMS.get("composernote") !== "0" };
      }
      if (cmd === "open_phpmyadmin") {
        if (PARAMS.get("pmafail") === "1") throw "phpMyAdmin is not installed. Install it from Tools > Components... first.";
        if (PARAMS.get("pmadbfail") === "1") throw "MariaDB is not running, so phpMyAdmin cannot connect. Start MariaDB first.";
        return "http://phpmyadmin.test";
      }
      if (cmd === "list_site_services") {
        if (args.name !== "laravel-app") return [];
        if (PARAMS.get("noprocfile") === "1") return [];
        return [
          { name: "web", id: args.name + ":web", command: "php -S 127.0.0.1:8081 -t public", running: PROC_RUNNING.web, log_path: "C:\\laragon\\logs\\laravel-app-web.log" },
          { name: "worker", id: args.name + ":worker", command: "php artisan queue:work --tries=3 --timeout=90 --sleep=1 --memory=256", running: PROC_RUNNING.worker, log_path: "C:\\laragon\\logs\\laravel-app-worker.log" }
        ];
      }
      if (cmd === "start_site_service") {
        if (PARAMS.get("procfail") === "1") return { started: [], failed: [args.service + ": could not start: port 8081 is in use"], skipped: [], notes: [] };
        if (args.service === "web") PROC_RUNNING.web = true;
        if (args.service === "worker") PROC_RUNNING.worker = true;
        return { started: [args.name + ":" + args.service], failed: [], skipped: [], notes: [] };
      }
      if (cmd === "stop_site_service") {
        if (args.service === "web") PROC_RUNNING.web = false;
        if (args.service === "worker") PROC_RUNNING.worker = false;
        return { started: [], failed: [], skipped: [], notes: ["stopped " + args.name + ":" + args.service] };
      }
      if (cmd === "stop_profile") {
        if (PARAMS.get("stopprofilefail") === "1") throw "profile 'Web klasik' does not exist";
        const profile = PROFILES.find((item) => item.name === args.name) || PROFILES[0];
        return { started: profile.services, failed: [], skipped: [], notes: [] };
      }
      if (cmd === "ngrok_situs") return PARAMS.get("ngroksitus") || null;
      if (cmd === "ngrok_start_situs") {
        return {
          site: args.name,
          host: `${args.name}.test`,
          replaced: PARAMS.get("ngrokreplace") || null,
          log_path: "C:\\larasan\\logs\\ngrok.log",
        };
      }
      if (cmd === "backup_otomatis") {
        if (PARAMS.get("backupgagal") === "1") throw "Backup of database larasan failed: mysqldump could not read the database (exit status: 2).";
        return null;
      }
      if (cmd === "save_profile") return null;
      if (cmd === "delete_profile") {
        if (PARAMS.get("hapusbawaan") === "1") {
          throw "profile 'Web klasik' is built in, so it cannot be deleted; change its contents instead";
        }
        return null;
      }
      if (cmd === "start_profile") {
        if (PROFILEFAIL) return { started: [], failed: ["node: the service is not installed"], skipped: [], notes: ["ngrok is not installed"] };
        const profile = PROFILES.find((item) => item.name === args.name) || PROFILES[0];
        // Berpindah: service yang menyala dan tidak ada di profil ini
        // dilaporkan berhenti, sama seperti backend.
        const menyala = (SNAPSHOT.services || [])
          .filter((service) => service.running || (MYSQL && service.id === "mysql"))
          .map((service) => service.id);
        const stopped = menyala.filter((id) => !profile.services.includes(id));
        return { started: profile.services, stopped, failed: [], skipped: ["ngrok (not installed)"], notes: [] };
      }
      if (cmd === "start_service") {
        // servicelambat=<ms>: menyalakan layanan ditahan selama itu, seperti
        // pekerjaan berat di tugas latar, supaya kabar kemajuan bisa diperiksa.
        const tahanLayanan = Number(PARAMS.get("servicelambat") || "0");
        if (tahanLayanan > 0) await delay(tahanLayanan);
        if (PARAMS.get("startfail") === "1") throw "could not start apache: httpd.exe exited with code 1";
        // repair=1: backend memasang ulang Apache dulu, seperti jalur
        // pemeriksaan modul yang sebenarnya.
        if (PARAMS.get("repair") === "1") {
          return "Apache 2.4.72-261209 was reinstalled because its installation was incomplete (0 module files found, 1 missing before the repair). running, pid 4412";
        }
        return null;
      }
      if (cmd === "stop_service") return null;
      if (cmd === "start_all") {
        catatAksi();
        return { started: ["apache", "php"], failed: [], skipped: [], notes: [] };
      }
      if (cmd === "stop_all") {
        catatAksi();
        // Bentuk laporan backend sama untuk start dan stop: `started` berisi
        // layanan yang berhasil disentuh, apa pun aksinya.
        if (PARAMS.get("stopall") === "sebagian") {
          return { started: ["apache", "php"], failed: ["mysql: still running"], skipped: [], notes: [] };
        }
        return { started: ["apache", "php", "mysql"], failed: [], skipped: [], notes: [] };
      }
      if (cmd === "open_url") return null;
      if (cmd === "autostart") return PARAMS.get("autostart") !== "off";
      if (cmd === "set_autostart") return args.enabled === true;
      if (cmd === "open_sqlsan") {
        if (PARAMS.get("sqlsanfail") === "1") throw "SQLsan is not installed. Install it from sqlsan.example, then try again.";
        return null;
      }
      if (cmd === "port_report") return [
        { port: 80, free: false, state: "in-use" },
        { port: 443, free: true, state: "free" },
        { port: 3306, free: true, state: "free" },
        { port: 9000, free: false, state: "in-use" }
      ];
      // Deploy: cek Linux dan paket hosting. `ceklinux=kosong` tidak menemukan
      // apa pun, `paket=gagal` menolak alamat hosting.
      if (cmd === "cek_linux") {
        if (PARAMS.get("ceklinux") === "gagal") {
          throw "Larasan could not read the site folder: Access is denied (os error 5)";
        }
        if (PARAMS.get("ceklinux") === "kosong") {
          return { temuan: [], berkas_diperiksa: 4, dipotong: false };
        }
        return {
          temuan: [
            {
              berkas: "app/Http/Controller.php",
              baris: 14,
              rujukan: "app/http/controller.php",
              ejaan_disk: "App/Http/Controller.php",
            },
            {
              berkas: "resources/views/home.blade.php",
              baris: 3,
              rujukan: "images/Logo.png",
              ejaan_disk: "images/logo.png",
            },
          ],
          berkas_diperiksa: 9,
          dipotong: false,
        };
      }
      if (cmd === "paket_hosting") {
        if (PARAMS.get("paket") === "gagal") {
          throw "the live address must start with http:// or https://";
        }
        return {
          zip: "C:\\larasan\\data\\paket\\larasan-app-hosting-20261231-104307.zip",
          berkas: 42,
          byte_berkas: 1048576,
          byte_zip: 524288,
          dilewati: 3,
          sql: args.sql !== null && args.sql !== undefined,
          penggantian: 7,
        };
      }
      if (cmd === "list_site_files") {
        if (args.name !== "laravel-app") throw "there is no site named " + args.name;
        if (PARAMS.get("emptyfiles") === "1") return [];
        return [
          { name: "app", is_dir: true, byte_size: 0, modified_at: 1700000000 },
          { name: "public", is_dir: true, byte_size: 0, modified_at: 1700000500 },
          { name: ".larasan-notes.txt", is_dir: false, byte_size: 42, modified_at: 1700000900 },
          { name: "index.php", is_dir: false, byte_size: 1734, modified_at: 1700000400 },
          { name: "README.md", is_dir: false, byte_size: 2097152, modified_at: 1699990000 }
        ];
      }
      if (cmd === "read_site_notes") {
        if (args.name !== "laravel-app") throw "there is no site named " + args.name;
        return NOTES_TEXT;
      }
      if (cmd === "write_site_notes") {
        if (args.name !== "laravel-app") throw "there is no site named " + args.name;
        if (PARAMS.get("notesfail") === "1") throw "the notes are 1258291 bytes, more than the 1048576 byte limit";
        NOTES_TEXT = String(args.text ?? "");
        return null;
      }
      if (cmd === "manifest_cadangan") {
        // B-20: manifest rusak, berkas cadangannya utuh.
        if (PARAMS.get("manifestrusak") !== "1") return null;
        return {
          sebab: "expected value at line 1 column 2",
          berkas: [
            { file: "mysql-blog-1700000300.sql", path: "C:\\laragon\\data\\backups\\mysql-blog-1700000300.sql", engine: "mysql", database: "", created_at: 0, byte_size: 4096 },
            { file: "mysql-blog-1700000200.sql", path: "C:\\laragon\\data\\backups\\mysql-blog-1700000200.sql", engine: "mysql", database: "", created_at: 0, byte_size: 2048 },
          ],
        };
      }
      if (cmd === "restore_database_paksa") {
        return {
          database: args.database,
          engine: "mysql",
          dump: args.dump,
          safety_backup: "C:\\laragon\\data\\backups\\mysql-blog-1700000400.sql",
          safety_bytes: 3072,
        };
      }
      if (cmd === "set_site_php") {
        PHPSWITCHED = true;
        // Laporan sinkronisasi: vhost situs ini ditulis ulang dengan versi baru.
        return { sites: [{ name: args.name, url: `http://${args.name}.test`, php_version: args.version, paused: false, problem: null }], skipped: [], removed: [] };
      }
      if (cmd === "list_backups") {
        if (NOLIST) throw "command list_backups not found";
        if (NOBACKUPS) return [];
        // Backup yang baru dibuat ikut masuk manifest, seperti backend yang
        // mencatatnya; tanpa itu panel tidak bisa menyebut ukurannya.
        // ?pgrestore=1 menambahkan satu backup PostgreSQL: entri itu harus
        // ditawarkan di daftar pulihkan, dengan mesin yang benar-benar dikirim.
        const denganPg = PARAMS.get("pgrestore") === "1"
          ? [...BACKUPS, { file: "postgres-larasan-1700000300.sql", path: "C:\\larasan\\data\\backups\\postgres-larasan-1700000300.sql", engine: "postgres", database: "larasan", created_at: 1700000300, byte_size: 4096 }]
          : BACKUPS;
        const dasar = PARAMS.get("banyak") === "1" ? BACKUPS_BANYAK : denganPg;
        return BARU_DIBUAT === null ? dasar : [...dasar, BARU_DIBUAT];
      }
      if (cmd === "restore_database") {
        if (RESTOREFAIL) throw "the restore was not started because the current contents of blog could not be saved first: could not write C:\\laragon\\data\\backups\\mysql-blog-1700000200.sql: access is denied";
        if (PARAMS.get("restorenosafety") === "1") {
          // Backend yang tidak bisa memastikan berkas cadangan pengamannya.
          return { database: args.database, engine: args.engine, dump: args.dump, safety_backup: null, safety_bytes: null };
        }
        return {
          database: args.database,
          engine: args.engine,
          dump: args.dump,
          safety_backup: "C:\\laragon\\data\\backups\\mysql-blog-1700000200.sql",
          safety_bytes: 2048,
        };
      }
      if (cmd === "ngrok_has_token") {
        return NGROK_TOKEN;
      }
      if (cmd === "ngrok_set_token") {
        if (!args.token || String(args.token).trim().length < 10) throw "that does not look like an ngrok authtoken";
        NGROK_TOKEN = true;
        return null;
      }
      if (cmd === "ngrok_url") {
        if (PARAMS.get("ngrourl") === "0") return null;
        return "https://contoh-tunnel.ngrok-free.app";
      }
      if (cmd === "hosts_preview") {
        if (PARAMS.get("hostsempty") === "1") return "";
        return "# Larasan\n127.0.0.1 laravel-app.test\n127.0.0.1 phpmyadmin.test\n# End Larasan\n";
      }
      if (cmd === "choose_free_ports") {
        await delay(200);
        if (PARAMS.get("portfail") === "1") throw "could not read the list of listening ports: access is denied";
        if (PARAMS.get("ports") === "free") return [];
        HTTP_PORT = Number(PARAMS.get("portmove") || "8889");
        return ["HTTP port 80 was in use (PID 4242), so Larasan switched to " + HTTP_PORT];
      }
      if (cmd === "make_cert") {
        TLS.add(args.name);
        return null;
      }
      if (cmd === "set_php_extension") {
        if (PARAMS.get("extfail") === "1") throw "could not write C:\\laragon\\etc\\php\\php.ini: access is denied";
        return null;
      }
      if (cmd === "clean_postgres_remnants") {
        if (PARAMS.get("cleanfail") === "1") throw "could not remove C:\\larasan\\data\\postgres\\PG_VERSION: access is denied";
        if (PARAMS.get("cleannone") === "1") {
          return {
            removed: false, files: 0, bytes: 0, paths: [],
            notes: [],
            message: "No PostgreSQL leftovers: data/postgres and data/secrets/postgres-*.txt were not found."
          };
        }
        return {
          removed: true, files: 3, bytes: 5120, paths: ["data/postgres", "data/secrets/postgres-password.txt"],
          notes: [],
          message: "PostgreSQL leftovers removed: 3 files, 5120 bytes"
        };
      }
      if (cmd === "save_settings") {
        if (SAVEAPPLY) SAVED = JSON.parse(JSON.stringify(args.settings));
        if (PARAMS.get("settingsfail") === "1") throw "invalid args `settings` for command `save_settings`: invalid value: integer `70000`, expected u16";
        return null;
      }
      if (cmd === "can_start_with_defaults") {
        if (PARAMS.get("defaultsmissing") === "1") throw "command can_start_with_defaults not found";
        return PARAMS.get("defaults") === "1";
      }
      if (cmd === "start_with_defaults") {
        if (PARAMS.get("defaultsrefuse") === "1") {
          throw "this state file was written by a newer Larasan, so it cannot be opened by this version. Install the newer Larasan instead of starting with default settings.";
        }
        // L4 jalur 2: berkas lama sudah dipindah, lalu pembukaan gagal. Backend
        // mengirim objek, bukan string.
        if (PARAMS.get("defaultsmovefail") === "1") {
          throw {
            message: "the data folder could not be opened after the old settings were moved aside",
            quarantine: "state.json.corrupt-20261219-101500",
          };
        }
        const snap = JSON.parse(JSON.stringify(SNAPSHOT));
        snap.notes = ["the unreadable state file was renamed to C:\\larasan\\data\\state.unreadable-20231219-021500.json"];
        return snap;
      }
      // Perintah jendela dari Tauri (plugin:window). Di peramban tiruan tidak
      // ada jendela sungguhan, tetapi panggilannya harus tercatat supaya bisa
      // diperiksa.
      if (cmd === "plugin:window|start_resize_dragging") return null;
      if (cmd === "plugin:window|start_dragging") return null;
      if (cmd === "open_path") {
        if (PARAMS.get("openpathfail") === "1") throw "could not open C:\\larasan\\logs: access is denied";
        return null;
      }
      // Perintah yang tidak dikenal TIDAK boleh diam. Mock yang mengembalikan
      // null untuk perintah tak dikenal membuat alur yang belum pernah diuji
      // tampak berhasil - persis bagaimana enam baris layanan yang tidak pernah
      // ada sempat lolos ke pengukuran. Kegagalan keras memunculkan lubangnya
      // pada render pertama.
      throw new Error("mock Tauri: perintah tidak dikenal: " + cmd);
    }
  };
})();
