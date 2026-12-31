// UI Larasan. Tata letak mengikuti acuan Laragon: daftar service di kiri,
// port di kanan, baris tombol di bawah, dan menu popup dari tombol Menu.
//
// Catatan perilaku:
// - Pesan aksi (simpan, buat proyek, gagal) tampil di banner dan tidak
//   ditimpa oleh refresh(); refresh hanya mengurus catatan startup.
// - Catatan startup yang datang sesudah aksi menunggu sampai banner hasil
//   aksi ditutup pengguna, lalu tampil. Satu aturan, tanpa antrean.
// - Panel tidak boleh menutupi banner; tinggi banner dipublikasikan lewat
//   variabel CSS --banner-space yang dipakai .panel.
// - Semua warna ada di styles.css; di sini tidak ada warna.

import { invoke } from "./bridge.js";
import { VERSION } from "./version.js";

// Port yang dibaca backend dari konfigurasi yang benar-benar dipakai service
// atau situs. `ports` kosong berarti angkanya tidak terbaca: UI menulis
// "unknown" beserta `berkas` yang dicoba, bukan mengulang angka pengaturan.
type PortTerbaca = {
  ports: number[];
  berkas: string[];
  galat: string | null;
};

type ServiceStatus = {
  id: string;
  display: string;
  running: boolean;
  pid: number | null;
  /** Port yang DIMINTA: harus bebas sebelum service dinyalakan. */
  ports: number[];
  uptime_secs: number | null;
  detail: string;
  /** Port yang tertulis di konfigurasi service, kalau backend mengirimnya. */
  port_aktif?: PortTerbaca | null;
  /**
   * Apakah layanan ini punya program yang bisa dinyalakan. Backend menghitung
   * dari disk. Tanpa medan ini (data lama) layanan dianggap terpasang.
   */
  installed?: boolean;
};

type PortInfo = { port: number; free: boolean; state: string };

// Satu versi Node.js/Python yang bisa dipasang, dari indeks resmi vendor.
type RuntimeVersion = {
  versi: string;
  url: string;
  checksum_url: string | null;
  catatan: string | null;
};

// Satu situs di daftar situs. `php_masalah` berisi satu kalimat siap tampil
// kalau PHP versi situs ini gagal dinyalakan; null atau tidak ada berarti
// situs ini sehat. Field-nya opsional supaya UI tetap jalan dengan backend
// yang belum mengirimnya.
type SiteView = {
  name: string;
  url: string;
  root: string;
  paused: boolean;
  tls: boolean;
  php: boolean;
  /** Versi PHP situs ini; null berarti mengikuti versi aktif. */
  php_version?: string | null;
  php_masalah?: string | null;
  /** Satu kalimat kalau sertifikat situs ini sudah kedaluwarsa. */
  tls_masalah?: string | null;
  document_root?: string | null;
  document_root_path?: string;
  butuh_htaccess?: boolean;
  /** Port yang didengarkan virtual host situs ini, dari berkas vhost-nya. */
  port?: PortTerbaca | null;
  /** Port FastCGI PHP situs ini, dari berkas vhost yang sama. */
  port_php?: PortTerbaca | null;
};

// Kalimat masalah PHP satu situs, atau null kalau tidak ada. Backend lama
// belum mengirim field ini: tidak ada field, null, dan string kosong semuanya
// berarti sehat, dan tidak ada apa pun yang ditampilkan.
// Kalimat sertifikat kedaluwarsa satu situs, atau null. Situs seperti ini
// dilayani lewat HTTP, jadi pengguna perlu tahu sebabnya dan dua jalan
// keluarnya: perbarui sertifikat, atau matikan HTTPS untuk situs itu.
function tlsProblem(site: SiteView): string | null {
  const raw = (site as { tls_masalah?: unknown }).tls_masalah;
  if (typeof raw !== "string") {
    return null;
  }
  const text = raw.trim();
  return text === "" ? null : text;
}

function siteProblem(site: SiteView): string | null {
  const raw = (site as { php_masalah?: unknown }).php_masalah;
  if (typeof raw !== "string") {
    return null;
  }
  const text = raw.trim();
  return text === "" ? null : text;
}

type ComponentView = {
  id: string;
  display: string;
  installed: string[];
  /** Versi yang foldernya ada di disk tetapi berkas programnya tidak. */
  tanpa_program?: string[];
  active: string | null;
  repair_checksum: string | null;
  ports?: Record<string, number> | null;
};

type Settings = {
  tld: string;
  http_port: number;
  https_port: number;
  mysql_port: number;
  php_fastcgi_port: number;
  web_server: string;
  hosts_path: string | null;
  backup_keep: number;
  backup_interval_hours: number;
  autostart_on_launch: boolean;
  system_php_dir: string | null;
  theme: string;
  auto_download_updates: boolean;
};

type Snapshot = {
  root: string;
  services: ServiceStatus[];
  sites: SiteView[];
  components: ComponentView[];
  settings: Settings;
  elevated: boolean;
  hosts_path: string;
  notes: string[];
  databases?: DatabaseAccess[];
  // Waktu backup otomatis terakhir yang berhasil (detik epoch) dan kegagalan
  // terakhir, kalau ada. Panel Database menyebut keduanya.
  backup_terakhir_detik?: number | null;
  backup_gagal_terakhir?: string | null;
  backup_terakhir_per_mesin?: Record<string, number>;
  backup_gagal_per_mesin?: Record<string, string>;
  www_path?: string;
  peringatan_lokasi?: string | null;
  migrasi_gagal?: string | null;
  peringatan_onedrive?: string | null;
  hosts_hanya_baca?: boolean;
  folder_data_lama?: string | null;
  folder_data_baru?: string | null;
};

// Keterangan sambungan database awal yang dibuat engine setelah service
// database menyala.
type DatabaseAccess = {
  engine: string;
  host: string;
  port: number;
  database: string;
  user: string;
  password_path: string;
  ready: boolean;
};

type ActionReport = {
  started: string[];
  failed: string[];
  skipped: string[];
  // Service yang dihentikan karena tidak ada di profil yang dinyalakan.
  // Backend lama belum mengirimnya; field yang tidak ada dianggap kosong.
  stopped?: string[];
  notes: string[];
};

// Hasil perintah clean_postgres_remnants: apa yang dihapus, berapa banyak, dan
// catatan apa pun yang membuat sebagian pembersihan tidak dikerjakan.
type CleanupReport = {
  removed: boolean;
  files: number;
  bytes: number;
  paths: string[];
  notes: string[];
  message: string;
};

// Bentuk SyncReport dari engine. reload_skipped baru dikirim engine versi
// berikutnya; kalau tidak ada, diperlakukan null (tidak ditebak dari snapshot).
type SyncReport = {
  files_written: number;
  hosts_changed: boolean;
  skipped_folders?: string[];
  reloaded?: "apache" | "nginx" | null;
  reload_skipped?: "not-running" | "not-installed" | "unchanged" | null;
  // t8: httpd.conf dipaksa mendengarkan 127.0.0.1 saja. Engine mengirim ini
  // supaya paksaan itu tidak diam-diam: pengguna yang ingin membuka situsnya
  // dari HP perlu tahu kenapa tidak bisa.
  listen_loopback_forced?: boolean;
  hosts_conflicts?: string[];
};
type Extension = { name: string; enabled: boolean };

// Satu berkas backup yang tercatat di manifest Larasan (data/backups/manifest.json).
// `path` dikirim engine supaya UI tidak menyusun jalur sendiri.
// B-20: keadaan manifest cadangan yang tidak terbaca, beserta berkas .sql yang
// masih ada di folder cadangan.
type ManifestCadanganView = {
  sebab: string;
  berkas: BackupEntry[];
};

type BackupEntry = {
  file: string;
  path: string;
  engine: string;
  database: string;
  created_at: number;
  // Ukuran berkas dari metadata. 0 berarti berkasnya tidak ada atau tidak
  // terbaca: backend tetap menampilkan backup seperti itu, dan restore-nya
  // dimatikan di baris itu.
  byte_size?: number | null;
};

// Hasil composer_run: situs, aksi, berhasil atau tidak, kode keluar, dan
// berkas log yang menerima seluruh keluaran composer.
type ComposerReport = {
  site: string;
  action: string;
  success: boolean;
  exit_code: number | null;
  log_path: string;
  // Apakah catatan "skrip proyek dilewati" benar-benar tertulis di log.
  // Backend lama belum mengirimnya; field yang tidak ada diperlakukan seperti
  // tertulis, supaya kalimat lamanya tetap dipakai.
  note_written?: boolean;
};

// Satu proses dari Procfile sebuah situs, apa adanya dari list_site_services.
// `id` dipakai backend untuk menyalakan dan menghentikan; `name` yang
// ditampilkan ke pengguna.
type SiteServiceEntry = {
  name: string;
  id: string;
  command: string;
  running: boolean;
  log_path: string;
};

// Satu entri di folder satu situs, apa adanya dari list_site_files. Backend
// tidak mengirim jenis berkas lain, jadi tidak ada kolom tambahan di sini.
type SiteFileEntry = {
  name: string;
  is_dir: boolean;
  byte_size: number;
  modified_at: number;
};

// Cek Linux: rujukan berkas yang ejaannya berbeda dari nama di disk. Satu
// baris per rujukan, dengan berkas dan nomor barisnya.
type CekLinuxTemuan = {
  berkas: string;
  baris: number;
  rujukan: string;
  ejaan_disk: string;
};

type CekLinuxLaporan = {
  temuan: CekLinuxTemuan[];
  berkas_diperiksa: number;
  dipotong: boolean;
};

// Paket hosting: zip yang sudah ditulis backend, beserta angkanya.
type PaketHostingLaporan = {
  zip: string;
  berkas: number;
  byte_berkas: number;
  byte_zip: number;
  dilewati: number;
  sql: boolean;
  penggantian: number;
};

// Hasil restore_database: database yang dipulihkan dan berkas cadangan pengaman
// isi lama (null kalau engine tidak menulisnya).
type RestoreReport = {
  database: string;
  engine: string;
  dump: string;
  safety_backup: string | null;
  // Ukuran berkas cadangan pengaman yang benar-benar ada; null kalau backend
  // tidak bisa memastikan berkasnya.
  safety_bytes: number | null;
};

// Profil multi-stack dari engine. UI hanya membacanya; definisi profil ada di
// crates/larasan-core/src/profiles.rs.
type Profile = {
  name: string;
  description: string;
  services: string[];
  web_server?: string | null;
  php_version?: string | null;
  mysql_version?: string | null;
  postgres_version?: string | null;
  // Dihitung backend (profiles::bawaan), bukan disalin ke UI: profil bawaan
  // boleh diubah isinya, tetapi namanya tetap dan tidak bisa dihapus.
  bawaan?: boolean;
};

type MenuNode = {
  label: string;
  icon?: string;
  action?: () => void;
  submenu?: MenuNode[];
  check?: boolean;
  separator?: boolean;
};

const SERVICE_COMPONENT: Record<string, string> = {
  apache: "apache",
  nginx: "nginx",
  php: "php",
  mysql: "mariadb",
  ngrok: "ngrok",
};


let snapshot: Snapshot | null = null;
let lastNotes = "";
let panelOpen: (() => void) | null = null;

// Profil bawaan engine. Dibaca terpisah dari snapshot (perintah `profiles`),
// supaya menu bisa menandai profil yang sedang aktif.
let profiles: Profile[] = [];
let profilesError = "";

const ICONS: Record<string, string> = {
  lock: '<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"><rect x="4" y="10" width="16" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/></svg>',
  stop: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"><rect x="5" y="5" width="14" height="14" rx="2"/></svg>',
  start: '<svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor"><path d="M7 4l13 8-13 8z"/></svg>',
  web: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 3 2.5 15 0 18M12 3c-2.5 3-2.5 15 0 18"/></svg>',
  database: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6"/><path d="M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/></svg>',
  terminal: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9l3 3-3 3M13 15h4"/></svg>',
  root: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>',
  m_app: '<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><rect x="3" y="3" width="18" height="18" rx="4"/></svg>',
  m_www: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="8"/><path d="M4 12h16M12 4c2.2 2.6 2.2 13.4 0 16M12 4c-2.2 2.6-2.2 13.4 0 16"/></svg>',
  m_quick: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="4" y="4" width="16" height="16" rx="2"/><path d="M12 8v8M8 12h8"/></svg>',
  m_tools: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M14 6a4 4 0 1 0 4 4l-9 9-4-4z"/></svg>',
  m_server: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="5" width="18" height="6" rx="2"/><rect x="3" y="13" width="18" height="6" rx="2"/></svg>',
  m_db: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><ellipse cx="12" cy="6" rx="7" ry="2.5"/><path d="M5 6v12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5V6"/></svg>',
  m_code: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M9 8l-4 4 4 4M15 8l4 4-4 4"/></svg>',
  m_start: '<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M7 4l13 8-13 8z"/></svg>',
  m_stop: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="5" y="5" width="14" height="14" rx="2"/></svg>',
  m_restart: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M20 12a8 8 0 1 1-2.3-5.6"/><path d="M20 4v5h-5"/></svg>',
  m_help: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="9"/><path d="M9.5 9a2.5 2.5 0 1 1 3.5 2.3c-.7.4-1 .9-1 1.7"/><path d="M12 17h.01"/></svg>',
  warn: '<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M12 3l9 16H3z"/><path d="M12 9v5M12 17h.01"/></svg>',
  m_quit: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M12 4v8"/><path d="M7.5 7a7 7 0 1 0 9 0"/></svg>',
  m_prefs: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="3"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1"/></svg>',
};

function icon(name: string): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = "ico";
  span.innerHTML = ICONS[name] ?? "";
  return span;
}

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) {
    throw new Error(`element ${id} was not found`);
  }
  return node as T;
}

// ---------------------------------------------------------------- banner

type BannerKind = "info" | "success" | "error";

// Tinggi banner dipakai .panel (lewat --banner-space) supaya panel berhenti
// di atas banner, bukan menutupinya.
function syncBannerSpace(): void {
  const node = document.getElementById("banner");
  // Tinggi spanduk ditambah jarak bawahnya (12 px, lihat .banner di
  // styles.css) dan sedikit kelonggaran. Tanpa jarak bawah itu, di jendela
  // kecil baris terakhir masih tertutup beberapa piksel.
  const height = !node || node.hidden ? 0 : node.getBoundingClientRect().height + 12 + 6;
  document.documentElement.style.setProperty("--banner-space", `${Math.round(height)}px`);
}

// Satu aturan: catatan startup tidak pernah menimpa banner hasil aksi. Banner
// hasil aksi hanya hilang kalau pengguna menutupnya atau aksi lain
// menggantikannya; catatan startup yang belum sempat tampil muncul pada
// refresh berikutnya sesudah itu.
let bannerHasilAksi = false;
let catatanTertunda = "";

function banner(
  message: string,
  kind: BannerKind = "info",
  detail = "",
  dariCatatanStartup = false,
): void {
  const node = el<HTMLDivElement>("banner");
  if (!message) {
    clearBanner();
    return;
  }
  bannerHasilAksi = !dariCatatanStartup;
  el("banner-text").textContent = message;
  node.className = `banner banner--${kind}`;
  node.title = detail;
  node.hidden = false;
  syncBannerSpace();
}

/// B-30: pekerjaan berat (menyalakan layanan, memasang komponen) berjalan di
/// tugas latar. Selama menunggu, banner menyebut apa yang sedang dikerjakan,
/// jadi jendela tidak terlihat membeku. Banner itu dibersihkan lagi sesudah
/// selesai, kecuali ada kabar lain yang menggantikannya.
/// Nomor urut perintah layanan. Pekerjaan layanan berjalan di tugas latar, jadi
/// urutan tugas bukan urutan klik; nomor ini yang membuat klik terakhir pengguna
/// menang (backend membuang nomor yang lebih lama).
let urutanLayananTerakhir = 0;

function urutanLayanan(): number {
  urutanLayananTerakhir += 1;
  return urutanLayananTerakhir;
}

function kabarKerja(teks: string): string {
  banner(teks, "info");
  return teks;
}

function selesaiKerja(teks: string): void {
  if (el("banner-text").textContent === teks) {
    clearBanner();
  }
}

function clearBanner(): void {
  const node = el<HTMLDivElement>("banner");
  node.hidden = true;
  node.className = "banner";
  node.title = "";
  el("banner-text").textContent = "";
  bannerHasilAksi = false;
  const tertunda = catatanTertunda;
  catatanTertunda = "";
  syncBannerSpace();
  if (tertunda !== "") {
    lastNotes = tertunda;
    banner(tertunda, "info", "", true);
  }
}

// Folder www yang tidak bisa ditulis pada sync terakhir, ditampilkan lagi di
// panel Sites.
let lastSkippedFolders: string[] | null = null;

function webServerLabel(id: string | null | undefined): string {
  if (id === "nginx") {
    return "Nginx";
  }
  if (id === "apache") {
    return "Apache";
  }
  return "The web server";
}

function webServerName(id: string | null | undefined): string {
  if (id === "nginx") {
    return "Nginx";
  }
  if (id === "apache") {
    return "Apache";
  }
  return "the web server";
}

// Satu kalimat yang menyebut apa yang benar-benar terjadi: berkas ditulis,
// hosts diubah atau tidak, dan apakah web server dimuat ulang.
function syncReportText(report: SyncReport): string {
  const files = `${report.files_written} vhost file${report.files_written === 1 ? "" : "s"} written`;
  const skipped = report.skipped_folders ?? [];
  const reloaded = report.reloaded ?? null;
  const reloadSkipped = report.reload_skipped ?? null;
  const hosts = `hosts ${report.hosts_changed ? "updated" : "unchanged"}`;

  let text: string;
  if (reloaded !== null) {
    // Apache dihentikan lalu dinyalakan ulang (stop+start), bukan reload:
    // semua koneksi putus dan PID berubah. Nginx memang memakai -s reload.
    const verb = reloaded === "nginx" ? "reloaded" : "restarted";
    text = `${files}, ${hosts}, ${webServerLabel(reloaded)} ${verb}`;
  } else if (reloadSkipped === "not-running") {
    const server = webServerLabel(snapshot?.settings.web_server ?? null);
    text = `${files}, ${hosts}. ${server} is not running, so the change applies the next time it starts`;
  } else if (reloadSkipped === "not-installed") {
    text = `${files}. No web server is installed yet, so nothing was reloaded`;
  } else if (reloadSkipped === "unchanged") {
    const server = webServerName(snapshot?.settings.web_server ?? null);
    text = `${files}, ${hosts}. No site configuration changed, so ${server} was left running`;
  } else {
    text = `${files}, ${hosts}`;
  }
  const conflicts = report.hosts_conflicts ?? [];
  if (conflicts.length > 0) {
    // Baris hosts milik pengguna tidak diubah Larasan, tapi pengguna harus tahu
    // situsnya mungkin tidak terbuka ke alamat yang dia harapkan.
    text += `. ${conflicts.length} line${conflicts.length === 1 ? "" : "s"} in your hosts file point a site somewhere else and were left alone: ${conflicts.join("; ")}`;
  }
  if (report.listen_loopback_forced === true) {
    text +=
      ". Apache listens on 127.0.0.1 only, so your sites are reachable from this computer and not from other devices on your network";
  }

  if (skipped.length > 0) {
    const noun = skipped.length === 1 ? "folder" : "folders";
    const verb = skipped.length === 1 ? "was" : "were";
    text += `, ${skipped.length} ${noun} in www ${verb} skipped`;
  }
  return `${text}.`;
}

function syncReportDetail(report: SyncReport): string {
  const skipped = report.skipped_folders ?? [];
  return skipped.length > 0 ? `Skipped in www: ${skipped.join(", ")}` : "";
}

function showSyncReport(report: SyncReport, prefix = ""): void {
  lastSkippedFolders = report.skipped_folders ?? [];
  banner(`${prefix}${syncReportText(report)}`, "success", syncReportDetail(report));
}

// Dipakai tombol Sync sites di dashboard dan tombol di panel Sites, supaya
// keduanya melaporkan hal yang sama.
async function runSyncSites(): Promise<void> {
  try {
    showSyncReport(await call<SyncReport>("sync_sites"));
    lastSyncAt = new Date();
  } catch {
    // Galat dari engine ditampilkan apa adanya oleh call().
  }
  await refresh();
}

// ---------------------------------------------------------------- helpers

async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    const hasil = await invoke<T>(command, args);
    // C16: percobaan ULANG yang berhasil menghapus banner galat yang
    // tertinggal. Hanya perintah yang sama: kegagalan sinkronisasi tidak boleh
    // hilang hanya karena perintah lain kebetulan berhasil sesudahnya.
    if (bannerGalatDari === command) {
      bannerGalatDari = null;
      clearErrorBanner();
    }
    return hasil;
  } catch (error) {
    banner(String(error), "error");
    bannerGalatDari = command;
    throw error;
  }
}

/// Perintah yang terakhir menampilkan banner galat, supaya hanya percobaan
/// ulang perintah itu yang menghapusnya.
let bannerGalatDari: string | null = null;

/// Menghapus banner galat yang masih tampil. Banner informasi (mis. catatan
/// startup) dibiarkan: itu bukan sisa kegagalan.
function clearErrorBanner(): void {
  const node = el<HTMLDivElement>("banner");
  if (!node.hidden && node.className.includes("banner--error")) {
    clearBanner();
  }
}

function componentOf(serviceId: string): ComponentView | undefined {
  const target = SERVICE_COMPONENT[serviceId];
  return snapshot?.components.find((item) => item.id === target);
}

function serviceVersion(serviceId: string): string {
  return componentOf(serviceId)?.active ?? "";
}

const THEMES: Array<[string, string]> = [
  ["light", "Light"],
  ["dark", "Dark"],
  ["blue", "Blue"],
];

function themeLabel(name: string): string {
  return THEMES.find(([value]) => value === name)?.[1] ?? name;
}

function applyTheme(name: string): void {
  const chosen = THEMES.some(([value]) => value === name) ? name : "light";
  document.documentElement.dataset.theme = chosen;
}

function megabytes(bytes: number): string {
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

// Ukuran berkas apa adanya. `megabytes` membulatkan ke MB, jadi berkas 512
// byte tampil sebagai "0.0 MB" dan berkas kosong tidak bisa dibedakan dari
// berkas yang hilang. Daftar backup memakai ini karena backup kecil itu biasa.
function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 bytes";
  }
  if (bytes < 1024) {
    return `${Math.round(bytes)} ${Math.round(bytes) === 1 ? "byte" : "bytes"}`;
  }
  if (bytes < 1048576) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  if (bytes < 1073741824) {
    return `${(bytes / 1048576).toFixed(1)} MB`;
  }
  return `${(bytes / 1073741824).toFixed(1)} GB`;
}

// Waktu ubah berkas situs, pendek dan tetap terbaca: 15 Nov 2023, 05:13.
function shortTime(epochSeconds: number): string {
  return new Date(epochSeconds * 1000).toLocaleString("en-GB", {
    day: "2-digit",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

// Ukuran satu entri folder situs: byte, KB, atau MB.
function bytesLabel(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }
  if (bytes < 1024) {
    return `${Math.round(bytes)} B`;
  }
  if (bytes < 1048576) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return megabytes(bytes);
}

// ---------------------------------------------------------------- dashboard

// Kegagalan terakhir per service: pesan galat dan tiga baris log terakhir.
// Baris yang gagal harus bisa menjelaskan dirinya sendiri, bukan hanya
// mengandalkan banner di bawah jendela.
const serviceFailures = new Map<string, { message: string; lines: string[] }>();

async function lastLogLines(serviceId: string, count = 3): Promise<string[]> {
  try {
    const lines = await invoke<string[]>("tail_log", { service: serviceId, lines: count });
    return Array.isArray(lines) ? lines.slice(-count) : [];
  } catch {
    // Log yang tidak terbaca bukan alasan menyembunyikan kegagalan.
    return [];
  }
}

// Port yang benar-benar dibaca backend dari konfigurasi. `null` berarti
// backend tidak melaporkannya (service tanpa berkas konfigurasi, atau backend
// lama); `ports` kosong di dalamnya berarti berkasnya tidak terbaca.
function portTerbaca(nilai: PortTerbaca | null | undefined): PortTerbaca | null {
  if (!nilai || !Array.isArray(nilai.ports)) {
    return null;
  }
  return {
    ports: nilai.ports.filter((port) => Number.isInteger(port)),
    berkas: Array.isArray(nilai.berkas) ? nilai.berkas.filter((jalur) => typeof jalur === "string") : [],
    galat: typeof nilai.galat === "string" ? nilai.galat : null,
  };
}

// Satu kalimat untuk port yang tidak terbaca: berkas yang dicoba dan sebabnya.
// Dipakai di tooltip dan di baris keterangan, supaya tidak ada angka pengaturan
// yang tampil seolah-olah itu keadaan sebenarnya.
function portUnknownText(port: PortTerbaca): string {
  const berkas = port.berkas.length ? port.berkas.join(", ") : "its configuration file";
  const sebab = port.galat ?? "the file could not be read";
  return `Port unknown: ${berkas}. ${sebab}`;
}

// Port yang diminta pengaturan untuk sebuah layanan. `null` untuk layanan yang
// tidak punya port di Preferences.
function portDiminta(service: ServiceStatus): number | null {
  const settings = snapshot?.settings;
  if (!settings) {
    return null;
  }
  if (service.id === "apache" || service.id === "nginx") {
    return settings.http_port;
  }
  if (service.id === "mysql") {
    return settings.mysql_port;
  }
  if (service.id === "php" || service.id.startsWith("php-")) {
    return settings.php_fastcgi_port;
  }
  return null;
}

// Port web satu situs dari berkas vhost-nya. Situs TLS memakai blok kedua
// (Larasan menulis blok HTTP lebih dulu), situs biasa blok pertama.
function portSitusTerpakai(site: SiteView): number | null {
  const port = portTerbaca(site.port);
  if (!port || port.ports.length === 0) {
    return null;
  }
  if (site.tls && port.ports.length > 1) {
    return port.ports[1];
  }
  return port.ports[0];
}

// Alamat yang bisa dibuka peramban untuk web server; hanya Apache dan Nginx
// yang melayani HTTP. Portnya yang dibaca dari konfigurasi, bukan yang diminta
// pengaturan: tautan ke port yang salah hanya membuka halaman gagal.
function webAddress(service: ServiceStatus): { text: string; url: string } | null {
  if (service.id !== "apache" && service.id !== "nginx") {
    return null;
  }
  const terbaca = portTerbaca(service.port_aktif);
  if (terbaca) {
    if (terbaca.ports.length === 0) {
      return null;
    }
    const aktif = terbaca.ports[0];
    return aktif === 80
      ? { text: "localhost", url: "http://localhost" }
      : { text: `localhost:${aktif}`, url: `http://localhost:${aktif}` };
  }
  const port = Number(snapshot?.settings.http_port ?? 80);
  return port === 80
    ? { text: "localhost", url: "http://localhost" }
    : { text: `localhost:${port}`, url: `http://localhost:${port}` };
}
// Kata keadaan yang sudah tertulis sendiri di baris layanan. Keterangan dari
// backend yang hanya mengulang kata itu tidak perlu ditulis dua kali.
const SERVICE_STATE_WORDS = new Set(["running", "stopped", "failed"]);

function renderServices(services: ServiceStatus[]): void {
  const list = el<HTMLDivElement>("service-list");
  list.innerHTML = "";

  services.forEach((service) => {
    // Service yang sudah menyala lagi tidak lagi dihitung gagal: kegagalan
    // lama hanya berlaku sampai keadaannya berubah.
    if (service.running) {
      serviceFailures.delete(service.id);
    }
    const failure = serviceFailures.get(service.id);
    const terpasang = service.installed !== false;
    // "stopped" berarti terpasang dan tinggal dinyalakan. Layanan yang
    // programnya tidak ada bukan itu, jadi keadaannya sendiri: not installed.
    const state = !terpasang
      ? "not installed"
      : service.running
        ? "running"
        : failure
          ? "failed"
          : "stopped";

    const row = document.createElement("div");
    row.className = `svc svc-${state.replace(/ /g, "-")}`;
    row.dataset.state = state;

    // Warna hanya penguat: keadaan yang sama juga terbaca dari teks di
    // barisnya (untuk yang berhenti atau gagal) dan dari label titiknya.
    const dot = document.createElement("span");
    dot.className = "svc-dot";
    dot.setAttribute("role", "img");
    dot.setAttribute("aria-label", `${service.display} is ${state}`);
    dot.title = `${service.display} is ${state}`;
    row.appendChild(dot);

    const name = document.createElement("span");
    name.className = "svc-name";
    name.textContent = service.display;
    // Keadaan menyala sudah terbaca dari titik dan sakelar; yang berhenti
    // atau gagal menyebut keadaannya dengan kata.
    if (state !== "running") {
      const stateText = document.createElement("span");
      stateText.className = "svc-state";
      stateText.textContent = state;
      name.appendChild(stateText);
    }
    row.appendChild(name);

    const version = document.createElement("span");
    version.className = "svc-version";
    version.textContent = serviceVersion(service.id);
    row.appendChild(version);

    // Port sebagai chip: diklik untuk melihat keadaan port itu. Angkanya yang
    // tertulis di konfigurasi service, bukan angka pengaturan; kalau berkasnya
    // tidak terbaca, chip-nya berkata "unknown" dan berkas yang dicoba ada di
    // tooltip dan di baris keterangan di bawah baris ini.
    const terbaca = portTerbaca(service.port_aktif);
    const ports = document.createElement("span");
    ports.className = "svc-ports";
    const angka = terbaca ? terbaca.ports : service.ports;
    for (const port of angka) {
      const chip = document.createElement("button");
      chip.className = "port-chip";
      chip.textContent = String(port);
      chip.title = terbaca
        ? `Port ${port}, read from ${terbaca.berkas[0] ?? "the configuration"}. Show what Larasan knows about it.`
        : `Show what Larasan knows about port ${port}`;
      chip.setAttribute("aria-label", `Port ${port}`);
      chip.addEventListener("click", () => openPortInfo(port));
      ports.appendChild(chip);
    }
    if (angka.length === 0) {
      const none = document.createElement("span");
      if (terbaca) {
        none.className = "svc-noport svc-port-unknown";
        none.textContent = "unknown";
        none.title = portUnknownText(terbaca);
      } else {
        none.className = "svc-noport";
        none.textContent = "-";
      }
      ports.appendChild(none);
    }
    row.appendChild(ports);

    // Alamat web server tetap ada di baris layanan: satu klik untuk memastikan
    // servernya menjawab, tanpa harus memilih salah satu situs.
    const address = terpasang ? webAddress(service) : null;
    if (!address) {
      const blank = document.createElement("span");
      // Web server yang portnya tidak terbaca tidak diberi tautan karangan:
      // kolomnya berkata "port unknown" dan alasannya ada di tooltip.
      if (terbaca && terbaca.ports.length === 0) {
        blank.className = "svc-address-gap svc-address-unknown";
        blank.textContent = "port unknown";
        blank.title = portUnknownText(terbaca);
      } else {
        blank.className = "svc-address-gap";
      }
      row.appendChild(blank);
    }
    if (address) {
      const open = document.createElement("button");
      open.className = "link-btn svc-address";
      open.textContent = address.text;
      if (service.running) {
        open.title = `Open ${address.url} in the browser`;
        open.addEventListener("click", () => {
          void call("open_url", { url: address.url }).catch(() => undefined);
        });
      } else {
        open.disabled = true;
        open.title = `Start ${service.display} to open ${address.url}`;
      }
      row.appendChild(open);
    }

    // Satu kolom tindakan untuk semua baris, urut dari yang paling masuk akal
    // dilakukan: memasang dulu kalau belum terpasang, lalu membaca log, lalu
    // menyimpan token. Dulu ketiganya tersebar di tiga kolom berbeda, dan mata
    // pengguna tidak tahu mana yang harus dibaca lebih dulu.
    const actions = document.createElement("span");
    actions.className = "svc-actions";
    if (!terpasang) {
      const pasang = document.createElement("button");
      pasang.className = "link-btn svc-action";
      pasang.textContent = `Install ${service.display}...`;
      pasang.title = `Open Components to install ${service.display}`;
      pasang.addEventListener("click", () => openComponents());
      actions.appendChild(pasang);
    }
    // Jalan pintas ke log: jendela yang sama dengan menu Tools > Log, sudah
    // terisi service ini dan 200 baris terakhir. Tidak ada log untuk program
    // yang tidak ada, jadi tautannya tidak ditawarkan.
    if (terpasang) {
      const log = document.createElement("button");
      log.className = "link-btn svc-action svc-log";
      log.textContent = "View log";
      log.title = `Read the last 200 lines of the ${service.display} log`;
      log.addEventListener("click", () => openLog(service.id));
      actions.appendChild(log);
    }
    row.appendChild(actions);

    // ngrok punya dua hal yang tidak dimiliki layanan lain: token rahasia
    // dan URL publik yang hanya ada selama tunnel menyala. Jalan masuknya
    // ditempel di baris layanan itu sendiri, bukan panel baru.
    if (service.id === "ngrok") {
      // Selalu ada, terpasang atau tidak: baris ini satu-satunya jalan menyimpan
      // token, dan tanpa token ngrok tidak pernah bisa dipakai.
      const token = document.createElement("button");
      token.className = "link-btn svc-log";
      token.textContent = "Set token...";
      token.title = "Save your ngrok authtoken. Larasan never shows it again.";
      const tokenState = document.createElement("span");
      tokenState.className = "svc-state";
      // Teks keadaan ini tidak boleh patah dua baris: di jendela 860 px ia
      // terjepit di antara dua tombol, dan "no token yet" terpotong jadi
      // "no token" + "yet".
      tokenState.style.whiteSpace = "nowrap";
      tokenState.textContent = "";
      token.addEventListener("click", () => {
        void (async () => {
          const answer = await askForm(
            "ngrok token",
            [
              {
                key: "token",
                label: "ngrok authtoken",
                hint: "Paste the token from your ngrok dashboard. Larasan stores it with owner-only permissions, never writes it to the log, and never shows it again. Saving a new token replaces the old one.",
                secret: true,
                validate: (raw) =>
                  raw.trim().length >= 10 ? null : "That does not look like an ngrok authtoken.",
              },
            ],
            "Save token",
          );
          if (answer === null) {
            return;
          }
          try {
            await call("ngrok_set_token", { token: answer.token.trim() });
            // Token tidak pernah ditampilkan lagi, hanya keadaannya.
            banner("ngrok token saved. The tunnel can be started now.", "success");
          } catch {
            // call() sudah menampilkan galatnya apa adanya.
            return;
          }
          await refresh();
        })();
      });
      actions.appendChild(token);
      actions.appendChild(tokenState);
      // Keadaan token dibaca dari backend, bukan dari teks yang pernah
      // diketik: setelah aplikasi dibuka ulang pun penandanya tetap benar.
      void call<boolean>("ngrok_has_token")
        .then((ada) => {
          tokenState.textContent = ada ? "token set" : "no token";
        })
        .catch(() => {
          // "Tidak tahu" bukan "belum ada token": keduanya menentukan apakah
          // tunnel bisa dinyalakan, jadi keadaannya harus terbaca beda.
          tokenState.textContent = "token state unknown";
          tokenState.title =
            "Larasan could not read whether an ngrok token is saved. Press Set token... to save one, or reopen this panel to ask again.";
        });

      if (service.running) {
        const url = document.createElement("button");
        url.className = "link-btn svc-log";
        url.textContent = "Show URL";
        url.title = "Ask ngrok for the public URL of this tunnel";
        url.addEventListener("click", () => {
          void (async () => {
            url.disabled = true;
            try {
              const alamat = await call<string | null>("ngrok_url");
              if (alamat) {
                banner(alamat, "success");
              } else {
                banner("ngrok has not printed a public URL yet. Check its log in a moment.", "info");
              }
            } catch {
              // call() sudah menampilkan galatnya apa adanya.
            } finally {
              url.disabled = false;
            }
          })();
        });
        row.appendChild(url);
      }
    }

    const spacer = document.createElement("span");
    spacer.className = "spacer";
    row.appendChild(spacer);

    if (!terpasang) {
      // Bukan sakelar yang dimatikan: sakelar yang tidak bisa ditekan tetap
      // terbaca sebagai sakelar, dan pengguna akan mencoba menekannya. Penanda
      // diam selebar kolom sakelar menjaga kolomnya tetap lurus, dan tombol di
      // sebelahnya membawa pengguna ke tempat pemasangannya.
      const diam = document.createElement("span");
      diam.className = "toggle-none";
      diam.setAttribute("aria-hidden", "true");
      diam.textContent = "\u2013";
      row.appendChild(diam);
      list.appendChild(row);
      return;
    }

    const toggle = document.createElement("button");
    toggle.className = service.running ? "toggle on" : "toggle";
    toggle.setAttribute("role", "switch");
    toggle.setAttribute("aria-checked", service.running ? "true" : "false");
    toggle.setAttribute("aria-label", `${service.display} service`);
    toggle.title = service.running ? `Stop ${service.display}` : `Start ${service.display}`;
    toggle.addEventListener("click", async () => {
      toggle.disabled = true;
      const starting = !service.running;
      const kerja = kabarKerja(
        starting ? `Working... starting ${service.display}` : `Working... stopping ${service.display}`,
      );
      try {
        if (service.running) {
          await call("stop_service", { id: service.id, urutan: urutanLayanan() });
          serviceFailures.delete(service.id);
        } else {
          const detail = await call<string>("start_service", { id: service.id, urutan: urutanLayanan() });
          serviceFailures.delete(service.id);
          // Pemasangan ulang otomatis terjadi tanpa pengguna menekan apa pun:
          // ia harus tahu kenapa aplikasinya berubah sendiri.
          if (detail.includes("was reinstalled")) {
            banner(detail, "info");
          }
        }
      } catch (error) {
        // Gagal menyalakan: simpan pesannya dan tiga baris log terakhir,
        // supaya barisnya bisa menjelaskan diri sendiri tanpa membuka log.
        if (starting) {
          serviceFailures.set(service.id, {
            message: String(error),
            lines: await lastLogLines(service.id),
          });
        }
      } finally {
        toggle.disabled = false;
        selesaiKerja(kerja);
      }
      await refresh();
    });
    row.appendChild(toggle);

    list.appendChild(row);

    // Port yang diminta pengaturan berbeda dari yang tertulis di konfigurasi.
    // Baris layanan tetap menampilkan angka yang sebenarnya; selisihnya
    // disebut di sini supaya tidak tampak seperti angka yang sama.
    if (terbaca) {
      const diminta = portDiminta(service);
      if (diminta !== null && terbaca.ports.length > 0 && !terbaca.ports.includes(diminta)) {
        const beda = document.createElement("p");
        beda.className = "svc-detail svc-port-beda";
        beda.textContent = `Preferences ask for port ${diminta}, but ${terbaca.berkas[0] ?? "the configuration"} uses ${terbaca.ports.join("/")}. Larasan shows what the file uses.`;
        beda.title = beda.textContent;
        list.appendChild(beda);
      }
      if (terbaca.ports.length === 0) {
        const kosong = document.createElement("p");
        kosong.className = "svc-detail svc-port-beda";
        kosong.textContent = portUnknownText(terbaca);
        kosong.title = kosong.textContent;
        list.appendChild(kosong);
      }
    }

    // Keterangan dari backend ("running, but port 9000 does not answer yet")
    // menjelaskan kenapa sebuah layanan belum siap. Field ini dulu tidak
    // pernah dibaca sama sekali, jadi satu-satunya penjelasan yang ada hilang.
    const detailText = typeof service.detail === "string" ? service.detail.trim() : "";
    if (detailText && terpasang) {
      // Judul baris selalu membawa keterangan penuh, termasuk saat teksnya
      // hanya mengulang keadaan yang sudah tertulis di baris itu.
      row.title = detailText;
      if (!SERVICE_STATE_WORDS.has(detailText.toLowerCase())) {
        const note = document.createElement("p");
        note.className = "svc-detail";
        note.textContent = detailText;
        note.title = detailText;
        list.appendChild(note);
      }
    }

    if (failure) {
      const box = document.createElement("div");
      box.className = "svc-failure";
      const text = document.createElement("p");
      text.className = "svc-failure-text";
      text.textContent = `${service.display} did not start: ${failure.message}`;
      box.appendChild(text);
      const pre = document.createElement("pre");
      pre.className = "svc-failure-log";
      pre.textContent = failure.lines.length
        ? failure.lines.join("\n")
        : "The log has no new lines. Open the full log for the reason.";
      box.appendChild(pre);
      box.appendChild(actionButton("Show full log", () => openLog(service.id)));
      // Jalan terakhir kalau pemeriksaan otomatis tidak cukup: buka folder
      // komponennya sendiri supaya pengguna bisa melihat isinya.
      box.appendChild(
        actionButton(
          service.id === "apache" ? "Open Apache folder" : "Open bin folder",
          () => {
            void call("open_path", {
              kind: service.id === "apache" ? "apache-bin" : "bin",
            }).catch(() => undefined);
          },
        ),
      );
      list.appendChild(box);
    }
  });

  updateSummary();
}

// Keadaan port yang dipakai Larasan: bebas, dipakai program lain, atau butuh
// Administrator. Dibuka dari chip port di baris layanan.
function openPortInfo(port: number): void {
  openPanel("Ports", (body) => {
    const note = document.createElement("p");
    note.className = "panel-note";
    note.textContent =
      "Free means Larasan can use the port. In use means another program holds it. Needs privilege means Windows asks for Administrator first.";
    const error = document.createElement("p");
    error.className = "panel-error hidden";
    const list = document.createElement("div");
    list.className = "port-rows";
    body.append(note, error, list);

    const load = async (): Promise<void> => {
      try {
        const report = await invoke<PortInfo[]>("port_report");
        list.innerHTML = "";
        const items = Array.isArray(report) ? report : [];
        if (items.length === 0) {
          const empty = document.createElement("p");
          empty.className = "panel-note";
          empty.textContent = "Larasan does not know any port yet. Start a service and try again.";
          list.appendChild(empty);
        }
        for (const item of items) {
          const row = document.createElement("div");
          row.className = item.port === port ? "port-row current" : "port-row";
          const label = document.createElement("span");
          label.className = "port-label";
          label.textContent = String(item.port);
          const state = document.createElement("span");
          state.className = "port-state";
          state.textContent = item.state;
          const free = document.createElement("span");
          free.className = "port-free";
          free.textContent = item.free ? "free" : "not free";
          row.append(label, state, free);
          list.appendChild(row);
        }
        error.classList.add("hidden");
        error.textContent = "";
      } catch (failure) {
        error.textContent = `Could not read the port list: ${String(failure)}`;
        error.classList.remove("hidden");
      }
    };

    const actions = panelActions(body);
    actions.appendChild(actionButton("Refresh", () => void load()));
    void load();
  });
}
// ---------------------------------------------------------------- zoom
//
// Skala tampilan dikendalikan aplikasi, bukan zoom bawaan WebView2: nilai
// disimpan di state, dijepit ke 100-150 persen, dan selalu bisa dikembalikan ke
// 100 persen dari menu atau Ctrl+0. Pengguna pernah memperbesar sampai UI tidak
// bisa dipakai dan tidak menemukan jalan kembali.
const ZOOM_MIN = 1;
const ZOOM_MAX = 1.5;
const ZOOM_STEP = 0.1;
let zoomSkala = 1;

function batasiZoom(nilai: number): number {
  if (!Number.isFinite(nilai)) {
    return 1;
  }
  const dijepit = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, nilai));
  return Math.round(dijepit * 100) / 100;
}

function terapkanZoom(nilai: number): void {
  zoomSkala = batasiZoom(nilai);
  // Backend menyimpan pilihan ini di state dan menerapkannya ke webview, jadi
  // nilainya tidak bergantung pada zoom bawaan peramban.
  void call("set_ui_zoom", { scale: zoomSkala }).catch(() => undefined);
}

function pasangPintasanZoom(): void {
  window.addEventListener(
    "keydown",
    (event) => {
      if (!event.ctrlKey || event.altKey) {
        return;
      }
      const tombol = event.key;
      if (tombol === "0") {
        event.preventDefault();
        terapkanZoom(1);
        return;
      }
      if (tombol === "+" || tombol === "=") {
        event.preventDefault();
        terapkanZoom(zoomSkala + ZOOM_STEP);
        return;
      }
      if (tombol === "-" || tombol === "_") {
        event.preventDefault();
        terapkanZoom(zoomSkala - ZOOM_STEP);
      }
    },
    // Capture: pintasan tetap bekerja walau fokus ada di dalam dialog atau di
    // kolom teks, dan tidak tertelan kontrol yang punya arti sendiri untuk "+".
    true,
  );
}

// ---------------------------------------------------------------- panel

/// Panel yang sedang terbuka bisa diminta menyegarkan dirinya.
///
/// C23: panel situs dibangun sekali dari snapshot saat dibuka, jadi keadaan di
/// belakangnya (layanan mati, situs dijeda) tidak pernah terlihat berubah.
/// Panel mendaftarkan cara membangun ulang dirinya di sini, dan penyegaran
/// dijalankan saat jendela kembali fokus dan saat status layanan diperbarui.
let panelSegarkan: (() => void) | null = null;

/// Penyegaran untuk panel yang SEDANG dibuka berikutnya. Dipasang sebelum
/// openPanel dipanggil, lalu dipakai openPanel. Dengan begitu panel lain tidak
/// pernah mewarisi penyegaran panel situs: itu yang membuat panel Log ikut
/// dibangun ulang saat jendela fokus.
let panelSegarkanBerikut: (() => void) | null = null;

/// Catatan situs yang sedang dibuka. Panel situs dibangun ulang saat jendela
/// kembali fokus, dan tanpa simpanan ini berkas catatan dibaca ulang dan
/// ketikan yang belum disimpan ikut terhapus.
let catatanSitus:
  | { name: string; text: string; sudahDibaca: boolean; tersimpan: string | null }
  | null = null;

function segarkanPanelTerbuka(): void {
  if (!el("panel").classList.contains("hidden")) {
    const kotak = document.querySelector<HTMLTextAreaElement>("#panel-body .site-notes");
    if (kotak && catatanSitus) {
      catatanSitus.text = kotak.value;
    }
    // C23: panel dibangun ulang dari snapshot terakhir. Snapshot itu sendiri
    // diperbarui oleh renderSnapshot (polling status dan sesudah tiap aksi
    // layanan), jadi pengguna yang menekan Stop melihat panelnya berubah tanpa
    // harus memindahkan fokus jendela.
    panelSegarkan?.();
  }
}

function openPanel(title: string, build: (body: HTMLDivElement) => void, autoHeight = false): void {
  panelSegarkan = panelSegarkanBerikut;
  panelSegarkanBerikut = null;
  el("panel-title").textContent = title;
  const body = el<HTMLDivElement>("panel-body");
  body.innerHTML = "";
  // Ukuran panel kembali ke bawaan sebelum isinya dibangun; panel yang butuh
  // lebih tinggi (Preferences) menambah kelasnya sendiri di dalam build().
  const panel = el("panel");
  panel.classList.remove("panel-tall");
  body.classList.remove("settings-body");
  build(body);
  panel.classList.toggle("panel-auto", autoHeight);
  panel.classList.remove("hidden");
  // Panel non-modal tetap harus bisa dipakai papan ketik: ia menerima fokus
  // saat dibuka, dan Escape menutupnya lalu mengembalikan fokus ke pembukanya.
  panelPembuka = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  panel.focus();
  syncBannerSpace();
}

/// Pembuka panel yang sedang terbuka, supaya Escape bisa mengembalikan fokus.
let panelPembuka: HTMLElement | null = null;

function closePanel(): void {
  el("panel").classList.add("hidden");
  const cleanup = panelOpen;
  panelOpen = null;
  if (cleanup) {
    cleanup();
  }
  // Fokus kembali ke tombol yang membuka panel, bukan tertinggal di panel yang
  // sudah tersembunyi.
  const pembuka = panelPembuka;
  panelPembuka = null;
  if (pembuka && document.contains(pembuka)) {
    pembuka.focus();
  }
  syncBannerSpace();
}

// Apakah panel dengan judul ini sedang terbuka. Dipakai sesudah aksi yang
// menyegarkan tampilan: panel yang sudah ditutup pengguna tidak boleh dibuka
// ulang sendiri.
function panelIsOpen(): boolean {
  return !el("panel").classList.contains("hidden");
}

function panelIs(title: string): boolean {
  return !el("panel").classList.contains("hidden") && el("panel-title").textContent === title;
}

function panelActions(body: HTMLDivElement): HTMLDivElement {
  const row = document.createElement("div");
  row.className = "panel-actions full";
  body.appendChild(row);
  return row;
}

function actionButton(label: string, onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.className = "link-btn";
  button.textContent = label;
  button.addEventListener("click", onClick);
  return button;
}

// ---------------------------------------------------------------- log

let logTimer = 0;

function stopLogTimer(): void {
  if (logTimer !== 0) {
    window.clearInterval(logTimer);
    logTimer = 0;
  }
}

function openLog(serviceId?: string): void {
  const services = snapshot?.services ?? [];
  openPanel("Log", (body) => {
    const tools = document.createElement("div");
    tools.className = "panel-actions full";
    const select = document.createElement("select");
    for (const service of services) {
      const option = document.createElement("option");
      option.value = service.id;
      option.textContent = service.display;
      select.appendChild(option);
    }
    if (serviceId) {
      select.value = serviceId;
    }
    select.setAttribute("aria-label", "Service to read the log from");
    const refreshButton = actionButton("Refresh", () => void load());
    const auto = document.createElement("input");
    auto.type = "checkbox";
    auto.checked = true;
    auto.id = "log-auto";
    const autoWrap = document.createElement("label");
    autoWrap.className = "ext-row";
    autoWrap.appendChild(auto);
    autoWrap.appendChild(document.createTextNode("Auto refresh"));
    // Folder log bisa dibuka dari sini juga: berkas yang tidak sedang dibaca
    // panel ini (mis. logs/backup.log saat backup gagal) ada di folder yang
    // sama. Perintahnya sama dengan tombol di kartu Composer.
    const openLogsFolder = actionButton("Open logs folder", () => {
      // call() sudah menampilkan alasan penolakan di banner; catch ini hanya
      // meredam rejection supaya tidak muncul sebagai galat tak tertangani.
      void call("open_path", { kind: "logs" }).catch(() => {
        /* call() already showed the reason in the banner */
      });
    });
    openLogsFolder.title = "Open the folder that holds the service logs";
    tools.append(select, refreshButton, autoWrap, openLogsFolder);
    body.appendChild(tools);

    // Galat ditampilkan di luar <pre>, supaya teks log tidak tercampur pesan.
    const error = document.createElement("p");
    error.className = "panel-error hidden";
    body.appendChild(error);

    const pre = document.createElement("pre");
    pre.setAttribute("aria-live", "polite");
    pre.textContent = "Reading the log...";
    body.appendChild(pre);

    // C1: baris yang dipotong backend ditandai di sini, supaya pengguna
    // melihat lognya memang dipotong dan bukan berhenti di tengah. Baris yang
    // tidak terpotong ditampilkan apa adanya.
    const tampilBaris = (lines: string[]): void => {
      pre.innerHTML = "";
      if (lines.length === 0) {
        pre.textContent = "The log is still empty.";
        return;
      }
      lines.forEach((line, index) => {
        const node = document.createElement("span");
        const terpotong =
          line.includes("[line cut:") || line.includes("earlier part of this line not shown");
        node.className = terpotong ? "log-line log-cut" : "log-line";
        node.textContent = index === lines.length - 1 ? line : `${line}\n`;
        pre.appendChild(node);
      });
    };

    let loading = false;
    const load = async (): Promise<void> => {
      if (loading) {
        return;
      }
      loading = true;
      try {
        const lines = await invoke<string[]>("tail_log", { service: select.value, lines: 200 });
        tampilBaris(lines);
        error.classList.add("hidden");
        error.textContent = "";
      } catch (failure) {
        error.textContent = `Could not read the log: ${String(failure)}`;
        error.classList.remove("hidden");
      } finally {
        loading = false;
      }
    };

    select.addEventListener("change", () => void load());
    auto.addEventListener("change", () => {
      stopLogTimer();
      if (auto.checked) {
        logTimer = window.setInterval(() => void load(), 4000);
      }
    });
    stopLogTimer();
    logTimer = window.setInterval(() => void load(), 4000);
    panelOpen = stopLogTimer;
    void load();
  });
}

// ---------------------------------------------------------------- php.ini

function openPhpIni(): void {
  openPanel("php.ini (read only)", (body) => {
    const note = document.createElement("p");
    note.className = "panel-note";
    note.textContent = "Larasan shows php.ini read only so a typo cannot break PHP. Use the PHP extensions panel for extensions, or open the etc folder and edit the file in your editor, then restart PHP.";
    body.appendChild(note);
    const tools = document.createElement("div");
    tools.className = "panel-actions";
    tools.appendChild(actionButton("Open the etc folder", () => void call("open_path", { kind: "etc" })));
    tools.appendChild(actionButton("Extensions...", () => void openExtensions()));
    body.appendChild(tools);

    const error = document.createElement("p");
    error.className = "panel-error hidden";
    body.appendChild(error);

    const pre = document.createElement("pre");
    pre.textContent = "Reading php.ini...";
    body.appendChild(pre);
    invoke<string>("read_php_ini")
      .then((text) => {
        pre.textContent = text;
      })
      .catch((failure: unknown) => {
        pre.textContent = "";
        error.textContent = `Could not read php.ini: ${String(failure)}`;
        error.classList.remove("hidden");
      });
  });
}

// ---------------------------------------------------------------- extensions

// Pratinjau blok hosts: pengguna melihat isi yang akan atau sedang dipakai
// Larasan tanpa membuka berkas hosts sendiri.
function openHostsPreview(): void {
  openPanel("Hosts preview", (body) => {
    const note = document.createElement("p");
    note.className = "panel-note";
    note.textContent =
      "This is the block Larasan writes to the hosts file: one line per site that is not paused, plus phpMyAdmin. Larasan replaces only its own block and leaves your other lines alone.";
    body.appendChild(note);
    const error = document.createElement("p");
    error.className = "panel-error hidden";
    body.appendChild(error);
    const pre = document.createElement("pre");
    pre.textContent = "Reading the hosts block...";
    body.appendChild(pre);
    invoke<string>("hosts_preview")
      .then((text) => {
        pre.textContent = text.trim() ? text : "No site is written to the hosts file yet.";
      })
      .catch((failure: unknown) => {
        pre.textContent = "";
        error.textContent = `Could not read the hosts preview: ${String(failure)}`;
        error.classList.remove("hidden");
      });
  }, true);
}

async function openExtensions(): Promise<void> {
  let extensions: Extension[] = [];
  try {
    extensions = await call<Extension[]>("php_extensions");
  } catch {
    return;
  }
  openPanel("PHP extensions", (body) => {
    const note = document.createElement("p");
    note.className = "panel-note";
    note.textContent = "Changes are written to php.ini. Restart PHP for them to take effect.";
    body.appendChild(note);
    const rows: { extension: Extension; state: HTMLSpanElement }[] = [];
    for (const extension of extensions) {
      const row = document.createElement("label");
      row.className = "ext-row";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = extension.enabled;
      const error = document.createElement("span");
      error.className = "ext-error";
      box.addEventListener("change", async () => {
        const wanted = box.checked;
        box.disabled = true;
        error.textContent = "";
        try {
          await call("set_php_extension", { name: extension.name, enabled: wanted });
          banner(`Extension ${extension.name} ${wanted ? "enabled" : "disabled"}. Restart PHP for it to take effect.`, "success");
        } catch (failure) {
          // Nilai centang dikembalikan: kotak tidak boleh berbohong soal
          // keadaan php.ini yang sebenarnya.
          box.checked = !wanted;
          error.textContent = `Not saved: ${String(failure)}`;
        } finally {
          box.disabled = false;
        }
      });
      row.appendChild(box);
      row.appendChild(document.createTextNode(extension.name));
      const state = document.createElement("span");
      state.className = "ext-state";
      row.appendChild(state);
      row.appendChild(error);
      body.appendChild(row);
      rows.push({ extension, state });
    }

    // Satu baris per ekstensi: apa yang benar-benar dimuat PHP, bukan hanya
    // apa yang diminta php.ini. Pengguna bisa melihat sendiri ekstensinya
    // hidup tanpa membuka berkas.
    void (async () => {
      let hasil: { name: string; enabled: boolean; loaded: boolean | null }[] = [];
      try {
        hasil = await call("php_extension_status");
      } catch {
        return;
      }
      const peta = new Map(hasil.map((item) => [item.name.toLowerCase(), item]));
      for (const { extension, state } of rows) {
        const info = peta.get(extension.name.toLowerCase());
        if (!info || info.loaded === null) {
          state.textContent = "";
          continue;
        }
        state.textContent = info.loaded ? "loaded" : "not loaded";
        state.classList.toggle("ext-state-ok", info.loaded);
        state.classList.toggle("ext-state-bad", !info.loaded);
      }
      const gagal = hasil.filter((item) => item.enabled && item.loaded === false);
      if (gagal.length > 0) {
        banner(
          `PHP did not load ${gagal.map((item) => item.name).join(", ")} even though php.ini enables it. Restart PHP, and check the log if it stays off.`,
          "error",
        );
      }
    })();
  });
}

// ---------------------------------------------------------------- preferences

type FieldKey =
  | "tld"
  | "http_port"
  | "https_port"
  | "mysql_port"
  | "php_fastcgi_port"
  | "backup_keep"
  | "backup_interval_hours";

type FieldSpec = {
  key: FieldKey;
  label: string;
  type: "text" | "number";
  validate: (raw: string) => string | null;
};

function portError(raw: string): string | null {
  const text = raw.trim();
  if (text === "") {
    return "Enter a port number.";
  }
  if (!/^\d+$/.test(text)) {
    return "Use digits only.";
  }
  const value = Number(text);
  if (value < 1 || value > 65535) {
    return "Use a port between 1 and 65535.";
  }
  return null;
}

function countError(raw: string): string | null {
  const text = raw.trim();
  if (text === "") {
    return "Enter a number.";
  }
  if (!/^\d+$/.test(text)) {
    return "Use a whole number.";
  }
  const value = Number(text);
  if (value < 1) {
    return "Keep at least 1 backup.";
  }
  if (value > 365) {
    return "Keep at most 365 backups.";
  }
  return null;
}

// Aturan TLD harus sama dengan aturan nama situs di engine: huruf kecil,
// angka dan tanda hubung, tanpa titik. "co.uk" bukan TLD yang sah di sini.
function tldError(raw: string): string | null {
  const text = raw.trim();
  if (text === "") {
    return "Enter a top-level domain such as test.";
  }
  if (!/^[a-z0-9][a-z0-9-]*$/.test(text)) {
    return "Use lowercase letters, digits and hyphens, without dots.";
  }
  if (text.endsWith("-")) {
    return "Do not end with a hyphen.";
  }
  return null;
}

// Interval backup: bilangan bulat jam, 0 berarti mati.
const jamError = (raw: string): string | null => {
  const teks = raw.trim();
  if (teks === "") {
    return null;
  }
  if (!/^\d+$/.test(teks)) {
    return "Use whole hours, for example 6; 0 turns automatic backups off.";
  }
  return null;
};

const SETTINGS_FIELDS: FieldSpec[] = [
  { key: "tld", label: "TLD", type: "text", validate: tldError },
  { key: "http_port", label: "Port HTTP", type: "number", validate: portError },
  { key: "https_port", label: "Port HTTPS", type: "number", validate: portError },
  { key: "mysql_port", label: "Port MySQL", type: "number", validate: portError },
  { key: "php_fastcgi_port", label: "Port PHP FastCGI", type: "number", validate: portError },
  { key: "backup_keep", label: "Keep backups", type: "number", validate: countError },
  {
    key: "backup_interval_hours",
    label: "Back up automatically every (hours, 0 = off)",
    type: "number",
    validate: jamError,
  },
];

// Satu bagian Preferences: judul, satu baris penjelasan, isian, lalu tombol
// aksi bagian itu sendiri. Bagian dipisah garis tipis, bukan kotak, supaya
// tiap kelompok terbaca sebagai satu hal dan tidak semua elemen berbobot sama.
function settingsSection(body: HTMLDivElement, title: string, hint: string): HTMLElement {
  const section = document.createElement("section");
  section.className = "settings-section";
  const heading = document.createElement("h3");
  heading.className = "settings-title";
  heading.textContent = title;
  const note = document.createElement("p");
  note.className = "settings-hint";
  note.textContent = hint;
  section.append(heading, note);
  body.appendChild(section);
  return section;
}

function sectionGrid(section: HTMLElement): HTMLDivElement {
  const grid = document.createElement("div");
  grid.className = "grid";
  section.appendChild(grid);
  return grid;
}

function sectionActions(section: HTMLElement): HTMLDivElement {
  const row = document.createElement("div");
  row.className = "settings-actions";
  section.appendChild(row);
  return row;
}

function openSettings(): void {
  if (!snapshot) {
    // C17: Preferences harus tetap terbuka walau data folder gagal dibaca.
    // Isinya tidak bisa ditampilkan, dan itu dikatakan apa adanya, bukan
    // dengan panel kosong yang membuat pengguna mengira pengaturannya hilang.
    openPanel("Preferences", (body) => {
      const pesan = document.createElement("p");
      pesan.className = "settings-warning";
      pesan.setAttribute("role", "alert");
      pesan.textContent =
        "Preferences cannot be shown while Larasan cannot read its data folder. Nothing here has been changed. Use Try again on the dashboard once the folder is readable.";
      body.appendChild(pesan);
      const buka = document.createElement("button");
      buka.textContent = "Open data folder";
      buka.addEventListener("click", () => {
        void call("open_path", { kind: "data" }).catch(() => undefined);
      });
      body.appendChild(buka);
    });
    return;
  }
  openPanel("Preferences", (body) => {
    el("panel").classList.add("panel-tall");
    // Kaki panel menempel di dasar: padding bawah badan panel dilepas supaya
    // tidak ada baris isi yang menyembul di bawah tombol Save.
    el("panel-body").classList.add("settings-body");
    // Lokasi proyek dan peringatan lokasi. Peringatan ini harus tetap terlihat
    // selama folder proyek berada di folder pemasangan: proyek pengguna hilang
    // kalau aplikasi dicopot, dan itu tidak boleh baru diketahui sesudahnya.
    if (snapshot?.peringatan_lokasi) {
      const warn = document.createElement("p");
      warn.className = "settings-warning";
      warn.setAttribute("role", "alert");
      warn.textContent = snapshot.peringatan_lokasi;
      body.appendChild(warn);
    }
    // Peringatan OneDrive: tidak memblokir, muncul sekali sampai pengguna
    // memilih. Tidak ada yang dipindahkan tanpa persetujuan.
    if (snapshot?.peringatan_onedrive) {
      const box = document.createElement("div");
      box.className = "settings-warning";
      box.setAttribute("role", "status");
      const teks = document.createElement("p");
      teks.className = "settings-warning-text";
      teks.textContent = snapshot.peringatan_onedrive;
      const aksi = document.createElement("div");
      aksi.className = "migrasi-actions";
      const tetap = document.createElement("button");
      tetap.className = "link-btn panel-btn";
      tetap.textContent = "Keep Documents";
      tetap.addEventListener("click", () => {
        tetap.disabled = true;
        void (async () => {
          try {
            await call("setujui_onedrive");
            banner("Projects stay in Documents, inside OneDrive.", "info");
            await refresh();
          } catch (failure) {
            banner(`That choice was not saved: ${String(failure)}`, "error");
            tetap.disabled = false;
          }
        })();
      });
      const lain = document.createElement("button");
      lain.className = "link-btn panel-btn";
      lain.textContent = "Choose another folder...";
      lain.addEventListener("click", () => {
        void (async () => {
          const isian = await askForm(
            "Folder for projects",
            [
              {
                key: "folder",
                label: "Absolute folder path outside OneDrive",
                hint: "Your projects move there the next time Larasan starts. Nothing is copied now.",
                placeholder: "D:\\Larasan\\www",
                validate: (raw) =>
                  /^([A-Za-z]:[\\/]|\\\\|\/)/.test(raw.trim())
                    ? null
                    : "Use an absolute path, for example D:\\Larasan\\www",
              },
            ],
            "Save this folder",
          );
          if (!isian) {
            return;
          }
          try {
            const pesan = await call<string>("pilih_folder_proyek", {
              folder: isian.folder.trim(),
            });
            banner(pesan, "info");
            await refresh();
          } catch (failure) {
            banner(`That folder was not saved: ${String(failure)}`, "error");
          }
        })();
      });
      aksi.append(tetap, lain);
      box.append(teks, aksi);
      body.appendChild(box);
    }
    // Keadaan 3 katalog: berkas hosts hanya-baca. Tidak menghalangi; situs dan
    // basis data tetap jalan, hanya nama domain lokal yang belum tertulis.
    // Dua langkah: Clear read-only dulu, lalu Write hosts now.
    if (snapshot?.hosts_path) {
      const box = document.createElement("div");
      box.className = "hosts-keadaan";
      const judul = document.createElement("h3");
      judul.textContent = snapshot.hosts_hanya_baca
        ? "The hosts file is read-only."
        : "Hosts file";
      const jaminan = document.createElement("p");
      jaminan.className = "hosts-jaminan";
      jaminan.textContent = snapshot.hosts_hanya_baca
        ? "Your sites and databases are fine. Only the local domain names are missing, so the sites will not open by name until the hosts file is written."
        : "Larasan writes the local domain names here. Writing again is safe: the block is replaced, and lines outside it are never touched.";
      const pathLabel = document.createElement("p");
      pathLabel.className = "hosts-path";
      pathLabel.textContent = snapshot.hosts_path;

      let atributBersih = !snapshot.hosts_hanya_baca;
      const actions = document.createElement("div");
      actions.className = "hosts-actions";

      const clear = document.createElement("button");
      clear.className = "primary";
      clear.textContent = "Clear read-only";
      const tulis = document.createElement("button");
      tulis.textContent = "Write hosts now";

      const aturTombol = (): void => {
        clear.hidden = atributBersih;
        // Write hosts now nonaktif selama atribut belum hilang.
        tulis.disabled = !atributBersih;
        tulis.title = atributBersih ? "" : "Clear the read-only attribute first";
        tulis.className = atributBersih ? "primary" : "";
      };

      const keterangan = document.createElement("p");
      keterangan.className = "hosts-keterangan";
      keterangan.textContent =
        "Clear read-only removes the read-only attribute, then Larasan writes the file. If Windows still refuses, run Larasan as administrator once.";
      const galat = document.createElement("p");
      galat.className = "hosts-galat";
      galat.hidden = true;

      clear.addEventListener("click", () => {
        clear.disabled = true;
        galat.hidden = true;
        void (async () => {
          try {
            const pesan = await call<string>("bersihkan_hanya_baca_hosts");
            atributBersih = true;
            aturTombol();
            banner(pesan, "success");
            await refresh();
          } catch (failure) {
            galat.hidden = false;
            galat.textContent = `Windows did not allow it. Run Larasan as administrator once, then press Clear read-only again. (${String(failure)})`;
          } finally {
            clear.disabled = false;
          }
        })();
      });
      tulis.addEventListener("click", () => {
        tulis.disabled = true;
        galat.hidden = true;
        void (async () => {
          try {
            await call("tulis_hosts_ulang");
            banner("Hosts file updated.", "success");
            await refresh();
          } catch (failure) {
            galat.hidden = false;
            galat.textContent = `The hosts file could not be written: ${String(failure)}`;
          } finally {
            aturTombol();
          }
        })();
      });

      actions.append(clear, tulis);
      aturTombol();
      box.append(judul, jaminan, pathLabel, actions, keterangan, galat);
      body.appendChild(box);
    }
    if (snapshot?.www_path) {
      const where = document.createElement("div");
      where.className = "settings-path";
      const label = document.createElement("span");
      label.textContent = `Projects folder: ${snapshot.www_path}`;
      const open = document.createElement("button");
      open.className = "link-btn panel-btn";
      open.textContent = "Open in Explorer";
      open.title = `Open ${snapshot.www_path}`;
      open.addEventListener("click", () => {
        void call("open_path", { kind: "www" }).catch(() => undefined);
      });
      where.append(label, open);
      body.appendChild(where);
    }

    const inputs = new Map<FieldKey, HTMLInputElement>();
    const errors = new Map<FieldKey, HTMLSpanElement>();

    const addField = (target: HTMLElement, spec: FieldSpec, hint?: string): void => {
      // Label hanya memuat nama, isian dan galatnya. Penjelasan satu baris
      // duduk di bawah label: kalau ikut di dalam label, tinggi selnya
      // berubah dan isian di sebelahnya ikut melar.
      const field = document.createElement("div");
      field.className = "field";
      const wrap = document.createElement("label");
      wrap.appendChild(document.createTextNode(spec.label));
      const input = document.createElement("input");
      input.type = spec.type;
      input.value = String(snapshot?.settings[spec.key] ?? "");
      if (spec.type === "number") {
        input.min = spec.key === "backup_interval_hours" ? "0" : "1";
        input.max =
          spec.key === "backup_keep" ? "365" : spec.key === "backup_interval_hours" ? "8760" : "65535";
        input.step = "1";
        input.inputMode = "numeric";
      }
      const error = document.createElement("span");
      error.className = "field-error";
      error.setAttribute("role", "alert");
      input.addEventListener("input", update);
      inputs.set(spec.key, input);
      errors.set(spec.key, error);
      wrap.append(input, error);
      field.appendChild(wrap);
      if (hint) {
        const note = document.createElement("span");
        note.className = "field-hint";
        note.textContent = hint;
        field.appendChild(note);
      }
      target.appendChild(field);
    };

    // --- Web server: TLD, jenis server, dan port HTTP/HTTPS.
    const webSection = settingsSection(body, "Web server", "How Larasan serves your sites on this machine.");
    const webGrid = sectionGrid(webSection);
    addField(webGrid, SETTINGS_FIELDS[0], "Sites open as name.<tld>, for example blog.test.");

    const webWrap = document.createElement("label");
    webWrap.appendChild(document.createTextNode("Web server"));
    const web = document.createElement("select");
    for (const [value, label] of [
      ["apache", "Apache"],
      ["nginx", "Nginx"],
    ]) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = label;
      web.appendChild(option);
    }
    web.value = snapshot?.settings.web_server ?? "apache";
    web.addEventListener("change", update);
    webWrap.appendChild(web);
    webGrid.appendChild(webWrap);

    addField(webGrid, SETTINGS_FIELDS[1]);
    addField(webGrid, SETTINGS_FIELDS[2]);

    // Tombol ini menulis ulang berkas vhost dan hosts, bukan sekadar memuat
    // ulang tampilan: labelnya harus menyebut aksinya.
    const webActions = sectionActions(webSection);
    const syncButton = actionButton("Sync sites", () => {
      void (async () => {
        syncButton.disabled = true;
        try {
          await runSyncSites();
        } finally {
          syncButton.disabled = false;
        }
      })();
    });
    syncButton.title = "Write the vhost files for every site and update the hosts file";
    webActions.appendChild(syncButton);
    const hostsButton = actionButton("Preview hosts", () => void openHostsPreview());
    hostsButton.title = "Show the lines Larasan writes to the hosts file, without opening it";
    webActions.appendChild(hostsButton);

    // --- PHP: satu port, plus jalan pintas ke berkas dan ekstensinya.
    const phpSection = settingsSection(body, "PHP", "The web server hands every PHP request to this port.");
    const phpGrid = sectionGrid(phpSection);
    addField(phpGrid, SETTINGS_FIELDS[4], "Leave it unless another program already uses it.");
    const phpActions = sectionActions(phpSection);
    const iniButton = actionButton("php.ini", openPhpIni);
    iniButton.title = "Show the php.ini that Larasan uses";
    const extButton = actionButton("Extensions", openExtensions);
    extButton.title = "Turn PHP extensions on or off";
    phpActions.append(iniButton, extButton);

    // --- Database
    const dbSection = settingsSection(body, "Database", "MariaDB keeps every site's database on this machine.");
    const dbGrid = sectionGrid(dbSection);
    addField(dbGrid, SETTINGS_FIELDS[3], "MariaDB listens on 127.0.0.1 only.");
    const dbActions = sectionActions(dbSection);
    const dbButton = actionButton("Open Database", openDatabase);
    dbButton.title = "Show the databases, users and backups";
    dbActions.appendChild(dbButton);

    // --- Ports: port yang dipakai program lain bisa dipindahkan dari panel
    // ini tanpa menutup Preferences. Hanya port yang benar-benar dipakai yang
    // berubah; port yang kosong dibiarkan. Service yang menyala tidak boleh
    // dipindah, karena portnya memang sedang dipegang prosesnya sendiri.
    const portsSection = settingsSection(
      body,
      "Ports",
      "If another program already uses one of the ports above, let Larasan move it.",
    );
    const portRow = document.createElement("div");
    portRow.className = "panel-actions full ports-row";
    const choosePorts = document.createElement("button");
    choosePorts.className = "link-btn panel-btn";
    choosePorts.textContent = "Choose other ports";
    choosePorts.setAttribute("aria-describedby", "ports-status");
    const portsStatus = document.createElement("span");
    portsStatus.className = "panel-note";
    portsStatus.id = "ports-status";
    portsStatus.setAttribute("role", "status");
    portRow.append(choosePorts, portsStatus);
    portsSection.appendChild(portRow);

    const runningServices = (snapshot?.services ?? [])
      .filter((service) => service.running)
      .map((service) => service.display);
    const anyRunning = runningServices.length > 0;
    if (anyRunning) {
      choosePorts.disabled = true;
      choosePorts.title = `Stop ${runningServices.join(", ")} first: a port cannot be moved while its service runs.`;
      portsStatus.textContent = `Stop every service first (${runningServices.join(", ")}): a port cannot be moved while its service runs.`;
    } else {
      portsStatus.textContent =
        "Larasan moves only the ports another program is using; the rest stay as they are.";
    }

    choosePorts.addEventListener("click", () => {
      if (choosePorts.dataset.busy === "1") {
        return;
      }
      const label = choosePorts.textContent ?? "";
      choosePorts.dataset.busy = "1";
      choosePorts.disabled = true;
      choosePorts.setAttribute("aria-busy", "true");
      choosePorts.textContent = "Checking ports...";
      void (async () => {
        try {
          const notes = await call<string[]>("choose_free_ports");
          if (!Array.isArray(notes) || notes.length === 0) {
            const message = "Every port Larasan needs is already free. Nothing was moved.";
            portsStatus.textContent = message;
            banner(message, "info");
          } else {
            const text = notes.join(" ");
            portsStatus.textContent = text;
            banner(text, "success");
            await refresh();
            // Hanya port yang bisa dipindah perintah ini yang disegarkan;
            // isian lain yang sedang diketik pengguna tidak disentuh.
            for (const key of ["http_port", "mysql_port"] as const) {
              const input = inputs.get(key);
              if (input) {
                input.value = String(snapshot?.settings[key] ?? input.value);
              }
            }
            update();
          }
        } catch {
          // call() sudah menampilkan galatnya di banner.
          portsStatus.textContent = "The ports could not be checked; see the message below.";
        } finally {
          choosePorts.dataset.busy = "0";
          choosePorts.removeAttribute("aria-busy");
          choosePorts.textContent = label;
          choosePorts.disabled = (snapshot?.services ?? []).some((service) => service.running);
        }
      })();
    });

    // --- Startup: dua hal berbeda, jadi dua centang yang terpisah.
    const startupSection = settingsSection(
      body,
      "Startup",
      "Two different things: whether Larasan opens by itself, and whether its services follow.",
    );
    // Baris centang dan tabel penjelasan menumpuk ke bawah, bukan ikut grid
    // isian: isinya kalimat, bukan kolom.
    const startupBody = document.createElement("div");
    startupBody.className = "startup-body";
    startupSection.appendChild(startupBody);

    const startupRow = (
      title: string,
      hint: string,
      id: string,
    ): { box: HTMLInputElement; status: HTMLSpanElement } => {
      const row = document.createElement("label");
      row.className = "ext-row startup-row";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.id = id;
      const text = document.createElement("span");
      text.className = "startup-text";
      const heading = document.createElement("strong");
      heading.textContent = title;
      const note = document.createElement("span");
      note.className = "field-hint";
      note.textContent = hint;
      text.append(heading, note);
      row.append(box, text);
      startupBody.appendChild(row);
      const status = document.createElement("span");
      status.className = "startup-status";
      status.setAttribute("role", "status");
      startupBody.appendChild(status);
      return { box, status };
    };

    const appStart = startupRow(
      "Start Larasan when Windows starts",
      "Larasan opens by itself after you sign in to Windows. Its services stay off until you press Start.",
      "start-with-windows",
    );
    const servicesStart = startupRow(
      "Start services when Larasan opens",
      "When Larasan opens, Apache, MySQL and PHP start too. Has no effect if Larasan itself is not running.",
      "start-services",
    );

    // Keadaan centang pertama dibaca dari registry, bukan dari state aplikasi:
    // centang harus menunjukkan apa yang benar-benar terjadi saat Windows
    // menyala.
    const readAutostart = async (): Promise<void> => {
      try {
        appStart.box.checked = await invoke<boolean>("autostart");
        appStart.status.textContent = "";
        // Tabel penjelasan ikut keadaan yang baru dibaca.
        paintMatrix();
      } catch (error) {
        appStart.status.textContent = `Could not read the Windows startup setting: ${String(error)}`;
      }
    };
    void readAutostart();
    appStart.box.addEventListener("change", () => {
      void (async () => {
        appStart.box.disabled = true;
        appStart.status.textContent = "Saving...";
        try {
          const actual = await invoke<boolean>("set_autostart", { enabled: appStart.box.checked });
          appStart.box.checked = actual;
          appStart.status.textContent = actual
            ? "Larasan will open when you sign in to Windows."
            : "Larasan will not open by itself.";
        } catch (error) {
          // Gagal menulis registry: centang kembali ke keadaan sebenarnya,
          // jangan tinggalkan centang yang tidak berpengaruh.
          appStart.status.textContent = `Windows did not accept the change: ${String(error)}`;
          await readAutostart();
        } finally {
          appStart.box.disabled = false;
        }
      })();
    });

    servicesStart.box.checked = snapshot?.settings.autostart_on_launch ?? false;
    servicesStart.box.addEventListener("change", update);
    servicesStart.status.textContent = "Saved with the other preferences.";

    // Tabel empat kemungkinan: pengguna bisa melihat akibat pilihannya.
    const matrix = document.createElement("table");
    matrix.className = "startup-matrix";
    const matrixHead = document.createElement("thead");
    const headRow = document.createElement("tr");
    for (const label of ["When Windows starts", "Services do not follow", "Services follow"]) {
      const cell = document.createElement("th");
      cell.textContent = label;
      headRow.appendChild(cell);
    }
    matrixHead.appendChild(headRow);
    matrix.appendChild(matrixHead);
    const matrixBody = document.createElement("tbody");
    const rows: Array<[string, string, string]> = [
      ["Larasan does not open", "You open Larasan; sites wait until you press Start.", "You open Larasan; sites run straight away."],
      ["Larasan opens", "Windows starts and Larasan opens; sites wait for Start.", "Windows starts, Larasan opens, sites run."],
    ];
    const cells: HTMLTableCellElement[] = [];
    for (const [label, off, on] of rows) {
      const tr = document.createElement("tr");
      const first = document.createElement("td");
      first.textContent = label;
      const second = document.createElement("td");
      second.textContent = off;
      const third = document.createElement("td");
      third.textContent = on;
      tr.append(first, second, third);
      cells.push(second, third);
      matrixBody.appendChild(tr);
    }
    matrix.appendChild(matrixBody);
    const matrixNote = document.createElement("p");
    matrixNote.className = "panel-note";
    matrixNote.textContent = "The highlighted row is what your two settings do now.";
    startupBody.append(matrix, matrixNote);

    const paintMatrix = (): void => {
      const opens = appStart.box.checked;
      const follows = servicesStart.box.checked;
      for (const cell of cells) {
        cell.classList.remove("current");
      }
      const index = (opens ? 1 : 0) * 2 + (follows ? 1 : 0);
      cells[index]?.classList.add("current");
    };
    appStart.box.addEventListener("change", paintMatrix);
    servicesStart.box.addEventListener("change", paintMatrix);
    paintMatrix();

    // --- Backups
    const backupSection = settingsSection(
      body,
      "Backups",
      "Every database backup Larasan makes stays in the data folder.",
    );
    const backupGrid = sectionGrid(backupSection);
    addField(backupGrid, SETTINGS_FIELDS[5], "The oldest backup is removed when a new one would go over this number.");
    addField(
      backupGrid,
      SETTINGS_FIELDS[6],
      "0 turns automatic backups off. A schedule missed while Larasan was closed runs once at the next start.",
    );
    const backupActions = sectionActions(backupSection);
    const folderButton = actionButton("Open data folder", () => {
      void call("open_path", { kind: "data" }).catch(() => undefined);
    });
    folderButton.title = "Open the folder that holds the backups";
    backupActions.appendChild(folderButton);

    // --- Updates
    const updateSection = settingsSection(
      body,
      "Updates",
      "Larasan can fetch a new version in the background and install it when you restart.",
    );
    const updateGrid = sectionGrid(updateSection);
    // Versi terpasang dibaca dari aplikasi, bukan ditulis tetap di sini.
    const versionField = document.createElement("div");
    versionField.className = "field";
    const versionLabel = document.createElement("span");
    versionLabel.className = "field-label";
    versionLabel.textContent = "Installed version";
    const versionValue = document.createElement("span");
    versionValue.className = "field-value";
    versionValue.id = "installed-version";
    versionValue.textContent = VERSION;
    versionField.append(versionLabel, versionValue);
    updateGrid.appendChild(versionField);

    const autoWrap = document.createElement("label");
    autoWrap.appendChild(document.createTextNode("Download updates automatically"));
    const autoBox = document.createElement("input");
    autoBox.type = "checkbox";
    autoBox.checked = snapshot?.settings.auto_download_updates ?? true;
    autoBox.addEventListener("change", update);
    autoWrap.appendChild(autoBox);
    updateGrid.appendChild(autoWrap);
    const updateActions = sectionActions(updateSection);
    const checkButton = actionButton("Check for updates", () => el("btn-update").click());
    checkButton.title = "Ask GitHub for the newest release";
    updateActions.appendChild(checkButton);

    // --- Appearance
    const themeSection = settingsSection(body, "Appearance", "The colours of this window.");
    const themeGrid = sectionGrid(themeSection);
    const themeWrap = document.createElement("label");
    themeWrap.appendChild(document.createTextNode("Theme"));
    const themeSelect = document.createElement("select");
    for (const [value, label] of THEMES) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = label;
      themeSelect.appendChild(option);
    }
    themeSelect.value = snapshot?.settings.theme ?? "light";
    themeWrap.appendChild(themeSelect);
    themeGrid.appendChild(themeWrap);

    // --- Maintenance: sisa PostgreSQL dari versi sebelumnya. Pembersihan yang
    // sama berjalan sekali saat aplikasi dibuka; tombol ini untuk menjalankannya
    // lagi dan melihat hasilnya sendiri.
    const careSection = settingsSection(body, "Maintenance", "Leftovers from earlier versions of Larasan.");
    const sisaHeading = document.createElement("h3");
    sisaHeading.className = "help-heading";
    sisaHeading.textContent = "PostgreSQL leftovers";
    const sisaNote = document.createElement("p");
    sisaNote.className = "panel-note";
    sisaNote.textContent =
      "Larasan no longer uses PostgreSQL. This button deletes data/postgres and data/secrets/postgres-*.txt if they are still there, and it cannot be undone.";
    const sisaRow = document.createElement("div");
    sisaRow.className = "setup-row";
    const sisaStatus = document.createElement("span");
    sisaStatus.className = "setup-state";
    sisaStatus.setAttribute("role", "status");
    const sisaButton = actionButton("Remove PostgreSQL leftovers", () => {
      void (async () => {
        sisaButton.disabled = true;
        sisaStatus.textContent = "Cleaning up...";
        try {
          const report = await call<CleanupReport>("clean_postgres_remnants");
          const catatan = report.notes.length > 0 ? ` ${report.notes.join(" ")}` : "";
          sisaStatus.textContent = `${report.message}${catatan}`;
          banner(report.message, report.removed ? "success" : "info");
        } catch {
          // call() sudah menampilkan galatnya di banner.
          sisaStatus.textContent = "Could not remove the PostgreSQL leftovers.";
        } finally {
          sisaButton.disabled = false;
        }
      })();
    });
    sisaRow.append(sisaButton, sisaStatus);
    careSection.append(sisaHeading, sisaNote, sisaRow);

    // --- Jump to: satu kontrol berisi sebelas bagian, pola dan gayanya ikut
    // jendela Log (select di baris panel-actions di kepala panel). Memilih satu
    // bagian menggulir daerah gulir Preferences ke judulnya dan memindahkan
    // fokus ke kontrol pertama di bagian itu, supaya pengguna papan tunas tidak
    // tersesat. Tata letak panel tidak berubah: hanya satu baris di kepala.
    const lompat = document.createElement("div");
    lompat.className = "panel-actions full settings-jump";
    const labelLompat = document.createElement("label");
    labelLompat.textContent = "Jump to";
    const pilihLompat = document.createElement("select");
    pilihLompat.className = "settings-jump-select";
    pilihLompat.setAttribute("aria-label", "Jump to a Preferences section");
    const JUDUL_BAGIAN = [
      "Hosts file",
      "Web server",
      "PHP",
      "Database",
      "Ports",
      "Startup",
      "Backups",
      "Updates",
      "Appearance",
      "Maintenance",
      "PostgreSQL leftovers",
    ];
    for (const judul of JUDUL_BAGIAN) {
      const opsi = document.createElement("option");
      opsi.value = judul;
      opsi.textContent = judul;
      pilihLompat.appendChild(opsi);
    }
    const cariJudul = (nama: string): HTMLElement | null => {
      const semua = [...body.querySelectorAll<HTMLElement>("h3")];
      return (
        semua.find((node) => node.textContent?.trim() === nama) ??
        (nama === "Hosts file"
          ? semua.find((node) => (node.textContent ?? "").startsWith("The hosts file")) ?? null
          : null)
      );
    };
    pilihLompat.addEventListener("change", () => {
      const target = cariJudul(pilihLompat.value);
      if (!target) {
        return;
      }
      body.scrollTop += target.getBoundingClientRect().top - body.getBoundingClientRect().top;
      const bagian = target.closest("section") ?? target.parentElement;
      const kontrol = bagian?.querySelector<HTMLElement>("input, select, textarea, button");
      kontrol?.focus();
    });
    lompat.append(labelLompat, pilihLompat);
    body.insertBefore(lompat, body.firstChild);

    const actions = document.createElement("div");
    actions.className = "panel-actions full settings-footer";
    body.appendChild(actions);
    const status = document.createElement("span");
    status.className = "panel-note";
    const spacer = document.createElement("span");
    spacer.className = "spacer";
    const save = document.createElement("button");
    save.className = "link-btn panel-btn primary";
    save.textContent = "Save";
    save.addEventListener("click", () => void saveSettings());
    const cancel = document.createElement("button");
    cancel.className = "link-btn panel-btn";
    cancel.textContent = "Cancel";
    cancel.addEventListener("click", closePanel);
    actions.append(status, spacer, save, cancel);

    function fieldError(spec: FieldSpec): string | null {
      const raw = inputs.get(spec.key)?.value ?? "";
      const own = spec.validate(raw);
      if (own !== null) {
        return own;
      }
      if (spec.key === "php_fastcgi_port") {
        const http = inputs.get("http_port")?.value.trim() ?? "";
        if (raw.trim() === http && http !== "") {
          return "Must differ from the HTTP port.";
        }
      }
      if (spec.key === "http_port") {
        const fastcgi = inputs.get("php_fastcgi_port")?.value.trim() ?? "";
        if (raw.trim() === fastcgi && fastcgi !== "") {
          return "Must differ from the PHP FastCGI port.";
        }
      }
      return null;
    }

    function valid(): boolean {
      for (const spec of SETTINGS_FIELDS) {
        if (fieldError(spec) !== null) {
          return false;
        }
      }
      return true;
    }

    function changed(): boolean {
      const current = snapshot?.settings;
      if (!current) {
        return false;
      }
      for (const spec of SETTINGS_FIELDS) {
        const raw = (inputs.get(spec.key)?.value ?? "").trim();
        if (spec.type === "text") {
          if (raw !== String(current[spec.key])) {
            return true;
          }
        } else if (Number(raw) !== Number(current[spec.key])) {
          return true;
        }
      }
      if (autoBox.checked !== (current.auto_download_updates ?? true)) {
        return true;
      }
      if (servicesStart.box.checked !== (current.autostart_on_launch ?? false)) {
        return true;
      }
      return web.value !== current.web_server;
    }

    function update(): void {
      for (const spec of SETTINGS_FIELDS) {
        const message = fieldError(spec);
        const error = errors.get(spec.key);
        const input = inputs.get(spec.key);
        if (error) {
          error.textContent = message ?? "";
        }
        if (input) {
          if (message !== null) {
            input.setAttribute("aria-invalid", "true");
          } else {
            input.removeAttribute("aria-invalid");
          }
        }
      }
      const dirty = changed();
      save.disabled = !valid() || !dirty;
      save.title = !valid()
        ? "Fix the fields marked in red first"
        : dirty
          ? "Save these preferences"
          : "Nothing has changed yet";
      status.textContent = dirty ? "" : "Nothing has changed yet.";
    }

    async function saveSettings(): Promise<void> {
      const base = snapshot?.settings;
      if (!base || !valid() || !changed()) {
        return;
      }
      const payload: Settings = {
        ...base,
        tld: (inputs.get("tld")?.value ?? base.tld).trim(),
        http_port: Number(inputs.get("http_port")?.value ?? base.http_port),
        https_port: Number(inputs.get("https_port")?.value ?? base.https_port),
        mysql_port: Number(inputs.get("mysql_port")?.value ?? base.mysql_port),
        php_fastcgi_port: Number(inputs.get("php_fastcgi_port")?.value ?? base.php_fastcgi_port),
        backup_keep: Number(inputs.get("backup_keep")?.value ?? base.backup_keep),
        backup_interval_hours: Number(
          inputs.get("backup_interval_hours")?.value ?? base.backup_interval_hours ?? 0,
        ),
        web_server: web.value,
        theme: themeSelect.value,
        auto_download_updates: autoBox.checked,
        autostart_on_launch: servicesStart.box.checked,
      };
      const portsMoved =
        payload.http_port !== base.http_port ||
        payload.https_port !== base.https_port ||
        payload.mysql_port !== base.mysql_port ||
        payload.php_fastcgi_port !== base.php_fastcgi_port ||
        payload.web_server !== base.web_server;
      save.disabled = true;
      try {
        await call("save_settings", { settings: payload });
        banner(
          portsMoved
            ? "Settings saved. Running services were stopped; press Start to run them on the new ports."
            : "Settings saved.",
          "success",
        );
        await refresh();
        for (const spec of SETTINGS_FIELDS) {
          const input = inputs.get(spec.key);
          if (input) {
            input.value = String(snapshot?.settings[spec.key] ?? input.value);
          }
        }
        web.value = snapshot?.settings.web_server ?? web.value;
        themeSelect.value = snapshot?.settings.theme ?? themeSelect.value;
        autoBox.checked = snapshot?.settings.auto_download_updates ?? autoBox.checked;
        servicesStart.box.checked = snapshot?.settings.autostart_on_launch ?? servicesStart.box.checked;
        paintMatrix();
      } catch {
        // call() sudah menampilkan galatnya di banner.
      } finally {
        update();
      }
    }

    // Ganti tema tidak boleh mengirim salinan pengaturan yang basi: port yang
    // baru disimpan harus ikut, dan isian yang sedang diketik tidak tersentuh.
    themeSelect.addEventListener("change", () => {
      void (async () => {
        const fresh = snapshot?.settings;
        if (!fresh) {
          return;
        }
        const wanted = themeSelect.value;
        applyTheme(wanted);
        try {
          await call("save_settings", { settings: { ...fresh, theme: wanted } });
          banner(`Theme saved: ${themeLabel(wanted)}.`, "success");
          await refresh();
        } catch {
          applyTheme(fresh.theme);
          themeSelect.value = fresh.theme;
        }
      })();
    });

    update();
  });
}

// ---------------------------------------------------------------- situs

// Saringan pencarian situs. Disimpan di sini supaya penyegaran snapshot tidak
// menghapus apa yang sedang diketik pengguna.
let siteFilter = "";
// Waktu sinkron terakhir di sesi ini. Sinkron tidak menyimpan waktunya di
// state, jadi ringkasan hanya menyebut waktu kalau memang baru terjadi.
let lastSyncAt: Date | null = null;

// Versi PHP yang dipakai semua situs, dipendekkan ke major.minor seperti di
// daftar situs.
function shortPhpVersion(versi?: string): string {
  const active = versi ?? snapshot?.components.find((item) => item.id === "php")?.active ?? "";
  const match = /^(\d+\.\d+)/.exec(active);
  return match ? match[1] : active || "-";
}

// Folder situs ditampilkan relatif terhadap folder Larasan, seperti www/blog.
function folderLabel(site: SiteView): string {
  const root = snapshot?.root ?? "";
  const path = site.root;
  if (root !== "" && path.toLowerCase().startsWith(root.toLowerCase())) {
    return path.slice(root.length).replace(/^[\\/]+/, "").replace(/\\/g, "/");
  }
  return path;
}

// Alamat situs mengikuti port yang sedang dipakai, supaya tautannya benar
// walau port HTTP bukan 80.
function siteUrlFor(name: string, tld: string, https: boolean): string {
  const settings = snapshot?.settings;
  const port = https ? Number(settings?.https_port ?? 443) : Number(settings?.http_port ?? 80);
  const scheme = https ? "https" : "http";
  const host = `${name}.${tld}`;
  const standard = https ? 443 : 80;
  return port === standard ? `${scheme}://${host}` : `${scheme}://${host}:${port}`;
}

function updateSummary(): void {
  const sites = snapshot?.sites ?? [];
  // Yang dihitung hanya layanan yang benar-benar terpasang: baris "not
  // installed" ada supaya pengguna bisa memasangnya, bukan untuk ikut dihitung
  // sebagai layanan yang seharusnya menyala.
  const services = (snapshot?.services ?? []).filter((service) => service.installed !== false);
  const running = services.filter((service) => service.running).length;
  const parts = [
    `${sites.length} ${sites.length === 1 ? "site" : "sites"}`,
    `${running} of ${services.length} services running`,
  ];
  if (lastSyncAt) {
    parts.push(`synced ${lastSyncAt.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`);
  }
  const summary = el("page-summary");
  if (summary) {
    summary.textContent = parts.join(" · ");
  }
  const servicesNote = el("services-summary");
  if (servicesNote) {
    servicesNote.textContent = `${running} of ${services.length} running`;
  }
  const toggleAll = document.getElementById("btn-toggle");
  if (toggleAll instanceof HTMLButtonElement) {
    toggleAll.textContent = running > 0 ? "Stop all" : "Start all";
    toggleAll.title = running > 0 ? "Stop every service" : "Start every service";
  }
}

// Panduan pertama kali digambar sebagai anak langsung #dashboard, tepat
// SEBELUM blok Services. Dulu kotak ini berada di dalam blok situs, dan karena
// blok Services berdiri lebih dulu di halaman, panduan terdorong ke bawah
// lipatan di jendela minimum 860x560: tiga langkah dan tombol Preferences /
// Components / + New site baru terlihat setelah menggulir.
function bersihkanPanduanPertama(): void {
  document.body.classList.remove("tanpa-situs");
  for (const node of document.querySelectorAll("#dashboard > .first-run")) {
    node.remove();
  }
}

function renderFirstRun(): void {
  const box = document.createElement("div");
  box.className = "first-run";
  // Penanda merek: berkas ikon yang sama dengan ikon jendela, bukan gambar
  // lain dan bukan teks saja.
  const logo = document.createElement("img");
  logo.className = "first-logo";
  logo.src = "icon.png";
  logo.alt = "";
  logo.width = 46;
  logo.height = 46;
  const title = document.createElement("h2");
  title.textContent = "Welcome to Larasan";
  const intro = document.createElement("p");
  intro.className = "first-intro";
  intro.textContent = "Three steps and your first site is running.";
  const list = document.createElement("ol");
  list.className = "first-steps";

  const components = snapshot?.components ?? [];
  const active = (id: string): string => components.find((item) => item.id === id)?.active ?? "";
  const webServer = snapshot?.settings.web_server === "nginx" ? "nginx" : "apache";
  const webLabel = webServer === "nginx" ? "Nginx" : "Apache";

  const step = (done: boolean, label: string, hint: string, action?: HTMLElement): void => {
    const item = document.createElement("li");
    item.className = done ? "first-step done" : "first-step";
    item.dataset.done = done ? "1" : "0";
    const mark = document.createElement("span");
    mark.className = "first-mark";
    mark.setAttribute("aria-hidden", "true");
    const text = document.createElement("span");
    text.className = "first-text";
    const heading = document.createElement("strong");
    heading.textContent = label;
    const note = document.createElement("span");
    note.className = "first-hint";
    note.textContent = hint;
    text.append(heading, note);
    item.append(mark, text);
    if (action) {
      item.appendChild(action);
    }
    list.appendChild(item);
  };

  // Folder versi yang ada tanpa berkas programnya bukan "Installed" dan bukan
  // "not installed": pengguna perlu tahu mana yang harus diperbaiki.
  const tanpaProgram = (id: string): string =>
    components.find((item) => item.id === id)?.tanpa_program?.[0] ?? "";
  const webVersion = active(webServer);
  const webHilang = tanpaProgram(webServer);
  step(webVersion !== "", `Pick a web server (${webLabel})`, webVersion !== ""
    ? `Installed: ${webLabel} ${webVersion}`
    : webHilang !== ""
      ? `Version ${webHilang} is on disk, but its program was not found. Reinstall it in Components.`
      : "Not installed yet. Preferences chooses Apache or Nginx.", actionButton("Preferences", openSettings));
  const phpVersion = active("php");
  const phpHilang = tanpaProgram("php");
  step(phpVersion !== "", "Choose a PHP version", phpVersion !== ""
    ? `Installed: PHP ${phpVersion}`
    : phpHilang !== ""
      ? `Version ${phpHilang} is on disk, but its program was not found. Reinstall it in Components.`
      : "Not installed yet. Components installs PHP.", actionButton("Components", () => void openComponents()));
  step(false, "Create your first site", "Larasan creates the folder, writes the vhost and hosts entry, and opens it.", actionButton("+ New site", openNewSite));

  box.append(logo, title, intro, list);
  // Sebelum blok Services, bukan sesudahnya: panduan adalah hal pertama yang
  // harus dibaca orang yang baru memasang Larasan.
  const dash = el<HTMLDivElement>("dashboard");
  const services = dash.querySelector(".services-block");
  if (services) {
    dash.insertBefore(box, services);
  } else {
    dash.appendChild(box);
  }
  // Blok situs yang kosong ikut disembunyikan: tanpa kelas ini blok itu hanya
  // menyisakan celah 18 px di bawah Services.
  document.body.classList.add("tanpa-situs");
}

// Keadaan 1 katalog: pemindahan folder data gagal saat pertama dijalankan.
// Kartu penuh menggantikan dashboard (bentuk .dash-error), bukan banner dan
// bukan dialog. Urutannya: judul, jaminan, apa yang dicoba, dua path, tombol,
// lalu Details tertutup. Tidak ada tombol yang berarti meninggalkan data.
function renderMigrasiGagal(): void {
  const pesan = snapshot?.migrasi_gagal ?? "";
  snapshot = snapshot;
  stopLogTimer();
  el("service-list").innerHTML = "";
  el("site-list").innerHTML = "";
  const box = el<HTMLDivElement>("dashboard-error");
  box.innerHTML = "";
  box.classList.remove("hidden");

  // Pesan backend menyebut apa yang tertinggal: folder data atau folder situs.
  // Judul dan daftar folder mengikuti, supaya layar ini tidak menyebut folder
  // data untuk masalah folder situs.
  const soalSitus = pesan.includes("sites folder");
  const title = document.createElement("h2");
  title.className = "keadaan-judul";
  title.textContent = soalSitus
    ? "Larasan could not move your sites folder."
    : "Larasan could not move your data folder.";

  const jaminan = document.createElement("p");
  jaminan.className = "keadaan-jaminan";
  jaminan.textContent =
    "Nothing was deleted. Your sites, databases, and backups are still in the old folder.";

  const dicoba = document.createElement("p");
  dicoba.className = "keadaan-ket";
  dicoba.textContent =
    "Larasan tried to move them to the new folder and stopped before changing anything.";

  const paths = document.createElement("dl");
  paths.className = "keadaan-paths";
  const tambahPath = (label: string, nilai: string | null | undefined): void => {
    if (!nilai) {
      return;
    }
    const dt = document.createElement("dt");
    dt.textContent = label;
    const dd = document.createElement("dd");
    dd.textContent = nilai;
    paths.append(dt, dd);
  };
  if (soalSitus) {
    tambahPath("Old folder", snapshot?.root ? snapshot.root.replace(/[\\/]+$/, "") + "\\www" : null);
    tambahPath("New folder", snapshot?.www_path);
  } else {
    tambahPath("Old folder", snapshot?.folder_data_lama);
    tambahPath("New folder", snapshot?.folder_data_baru);
  }

  const actions = document.createElement("div");
  actions.className = "dash-error-actions keadaan-actions";
  const coba = document.createElement("button");
  coba.className = "primary";
  coba.textContent = "Try again";
  coba.addEventListener("click", () => {
    coba.disabled = true;
    coba.textContent = "Trying...";
    void (async () => {
      try {
        await call<string[]>("migrasi_ulang");
        await refresh();
      } catch (failure) {
        banner(`Migration could not run: ${String(failure)}`, "error");
      } finally {
        coba.disabled = false;
        coba.textContent = "Try again";
      }
    })();
  });
  const bukaLama = document.createElement("button");
  bukaLama.textContent = "Open the old folder";
  bukaLama.addEventListener("click", () => {
    void call("open_path", { kind: "data-lama" }).catch(() => undefined);
  });
  actions.append(coba, bukaLama);

  // Percobaan kedua yang juga gagal: sebut apa yang bisa dilakukan pengguna.
  const saran = document.createElement("p");
  saran.className = "keadaan-saran";
  saran.hidden = true;
  saran.textContent =
    "Larasan cannot move the folder because Windows does not allow it. Move the folder yourself, then press Try again.";

  const details = document.createElement("details");
  details.className = "keadaan-details";
  const summary = document.createElement("summary");
  summary.textContent = "Details";
  const rincian = document.createElement("p");
  rincian.className = "keadaan-rincian";
  rincian.textContent = pesan;
  // Dua jalan keluar yang tidak menghilangkan apa pun, di dalam Details dan
  // bukan sebagai tombol primary. Keduanya menuntut kata kunci.
  const aksiKecil = document.createElement("div");
  aksiKecil.className = "keadaan-aksi-kecil";

  const folderLain = document.createElement("button");
  folderLain.className = "keadaan-salin";
  folderLain.textContent = "Choose a different data folder";
  folderLain.addEventListener("click", () => {
    void (async () => {
      const isian = await askForm(
        "Choose a different data folder",
        [
          {
            key: "folder",
            label: "Absolute folder path that Larasan can write to",
            hint: "Nothing is copied now. Larasan will move your data there the next time it starts.",
            placeholder: "D:\\Larasan\\data",
            validate: (raw) =>
              /^([A-Za-z]:[\\/]|\\\\|\/)/.test(raw.trim())
                ? null
                : "Use an absolute path, for example D:\\Larasan\\data",
          },
        ],
        "Continue",
      );
      if (!isian) {
        return;
      }
      const folder = isian.folder.trim();
      const konfirmasi = await askForm(
        "Move your data there?",
        [
          {
            key: "confirm",
            label: `Type move to send your data to ${folder}`,
            hint: `Larasan will move your data from the old folder to ${folder} the next time it starts. Nothing is copied now.`,
            validate: (raw) =>
              raw.trim().toLowerCase() === "move"
                ? null
                : "Type move to confirm, or Cancel to keep looking.",
          },
        ],
        "Save this folder",
      );
      if (!konfirmasi) {
        return;
      }
      try {
        const pesan = await call<string>("pilih_folder_data", { folder });
        banner(pesan, "info");
        await refresh();
      } catch (failure) {
        banner(`That folder was not saved: ${String(failure)}`, "error");
      }
    })();
  });

  const folderLama = document.createElement("button");
  folderLama.className = "keadaan-salin";
  folderLama.textContent = "Keep using the old folder for now";
  folderLama.title = "Nothing is moved; this can be changed later";
  folderLama.addEventListener("click", () => {
    void (async () => {
      const konfirmasi = await askForm(
        "Keep using the old folder?",
        [
          {
            key: "confirm",
            label: "Type keep to use the old folder for now",
            hint: "Your data stays where it is and Larasan uses it as before. Nothing is deleted or moved, and you can move it to a new folder later.",
            validate: (raw) =>
              raw.trim().toLowerCase() === "keep"
                ? null
                : "Type keep to confirm, or Cancel to keep trying.",
          },
        ],
        "Keep using the old folder",
      );
      if (!konfirmasi) {
        return;
      }
      try {
        const pesan = await call<string>("pakai_folder_lama");
        banner(pesan, "info");
        await refresh();
      } catch (failure) {
        banner(`That choice was not saved: ${String(failure)}`, "error");
      }
    })();
  });

  aksiKecil.append(folderLain, folderLama);

  const salin = document.createElement("button");
  salin.className = "keadaan-salin";
  salin.textContent = "Copy details";
  salin.addEventListener("click", () => {
    void navigator.clipboard.writeText(pesan).then(
      () => banner("Details copied.", "success"),
      () => banner("Details could not be copied.", "error"),
    );
  });
  details.append(summary, rincian, salin);

  // Dua jalan keluar yang tidak menghilangkan apa pun tampil di luar Details,
  // di baris tombol yang sama. Sebelumnya keduanya tersembunyi di dalam
  // Details, jadi di jendela pendek pengguna tidak menemukannya sama sekali.
  actions.append(aksiKecil);
  box.append(title, jaminan, dicoba, paths, actions, saran, details);

  // Berapa kali tombol Try again ditekan di sesi ini: percobaan kedua yang
  // gagal memunculkan kalimat saran.
  let percobaan = 0;
  coba.addEventListener("click", () => {
    percobaan += 1;
    if (percobaan >= 2) {
      saran.hidden = false;
    }
  });
}

// Keadaan 2 katalog: salinan Larasan lain sedang berjalan. Jendela ini tidak
// membuka engine sama sekali, jadi tidak ada state atau hosts yang disentuh.
// "Switch to the running copy" tidak ditawarkan karena tidak bisa benar-benar
// berpindah; primary menjadi Close this window, sesuai katalog.
function renderKonflikInstance(info: {
  pid: number;
  exe: string | null;
  data: string | null;
  alasan?: string | null;
  kunci?: string | null;
}): void {
  // Dua sebab yang berbeda, dua penjelasan yang berbeda. "Berkas kunci dipegang
  // program lain" bukan "Larasan sudah berjalan": menampilkan PID mati sebagai
  // pelaku membuat pengguna tidak punya jalan keluar.
  const ditahanProgramLain = info.alasan === "program_lain";
  snapshot = null;
  stopLogTimer();
  el("service-list").innerHTML = "";
  el("site-list").innerHTML = "";
  const box = el<HTMLDivElement>("dashboard-error");
  box.innerHTML = "";
  box.classList.remove("hidden");

  // Penanda di body: daftar situs dan kepala tabelnya disembunyikan lewat CSS
  // juga, supaya render berikutnya (mis. dari polling status) tidak
  // memunculkannya lagi di bawah kartu.
  document.body.classList.add("konflik-instance");
  el("site-list").classList.add("hidden");
  el("site-head").classList.add("hidden");
  el("sites-empty").classList.add("hidden");
  // Layar ini berarti "tidak ada yang terjadi, tidak ada yang berubah", jadi
  // hanya tombol jendela dan Close this window yang boleh bekerja. Kontrol lain
  // dinonaktifkan, bukan dibiarkan: menekan Sync di layar ini hanya akan
  // menghasilkan kegagalan yang tidak dimengerti pengguna.
  for (const id of [
    "menu-button",
    "site-search",
    "btn-sync",
    "btn-new-site",
    "btn-help",
    "btn-question",
    "btn-preferences",
    "btn-update",
  ]) {
    const node = document.getElementById(id) as HTMLButtonElement | null;
    if (node) {
      node.disabled = true;
      node.setAttribute("aria-disabled", "true");
    }
  }

  const title = document.createElement("h2");
  title.className = "keadaan-judul";
  title.textContent = ditahanProgramLain
    ? "Larasan could not start."
    : "Larasan is already running.";

  const siapa = document.createElement("p");
  siapa.className = "keadaan-ket";
  siapa.textContent = ditahanProgramLain
    ? "The instance lock file is held open by another program, not by Larasan. An antivirus scan, a backup tool, a text editor or an Explorer preview can do this."
    : `Another copy is running from ${info.exe ?? "another folder"} (process ${info.pid}) and is using the data folder below.`;

  const paths = document.createElement("dl");
  paths.className = "keadaan-paths";
  const dt = document.createElement("dt");
  dt.textContent = "Data folder";
  const dd = document.createElement("dd");
  dd.textContent = info.data ?? "unknown";
  paths.append(dt, dd);
  if (ditahanProgramLain && info.kunci) {
    const dtKunci = document.createElement("dt");
    dtKunci.textContent = "Lock file";
    const ddKunci = document.createElement("dd");
    ddKunci.textContent = info.kunci;
    paths.append(dtKunci, ddKunci);
  }

  const akibat = document.createElement("p");
  akibat.className = "keadaan-ket";
  akibat.textContent =
    "Two copies would overwrite each other's sites and hosts file, so this window did not start. Nothing has been changed.";

  const actions = document.createElement("div");
  actions.className = "dash-error-actions keadaan-actions";

  // Jalan keluar di dalam aplikasi: periksa ulang, dan untuk berkas kunci yang
  // dipegang program lain, hapus berkasnya setelah pengguna mengonfirmasi.
  const status = document.createElement("p");
  status.className = "keadaan-saran";

  const periksa = document.createElement("button");
  periksa.textContent = "Check again";
  periksa.addEventListener("click", () => {
    periksa.disabled = true;
    status.textContent = "";
    void invoke<string | boolean>("periksa_kunci_instance")
      .then(() => {
        status.textContent = "The lock is free now. Close this window, then open Larasan again.";
      })
      .catch((err: unknown) => {
        status.textContent =
          typeof err === "string" && err !== ""
            ? err
            : "Larasan still cannot take the lock. Close the program that has the file open, then try again.";
      })
      .finally(() => {
        periksa.disabled = false;
      });
  });
  actions.append(periksa);

  if (ditahanProgramLain) {
    const hapus = document.createElement("button");
    hapus.className = "danger";
    hapus.textContent = "Delete the lock file";
    hapus.addEventListener("click", () => {
      const yakin = window.confirm(
        "Delete the lock file? Only do this if no other program is using it. Nothing else in the data folder is touched.",
      );
      if (!yakin) {
        return;
      }
      hapus.disabled = true;
      void invoke("hapus_kunci_instance")
        .then(() => {
          status.textContent =
            "The lock file is gone. Close this window, then open Larasan again.";
        })
        .catch((err: unknown) => {
          status.textContent =
            typeof err === "string" && err !== ""
              ? err
              : "The lock file could not be deleted.";
          hapus.disabled = false;
        });
    });
    actions.append(hapus);
  }

  const tutup = document.createElement("button");
  tutup.className = "primary";
  tutup.textContent = "Close this window";
  tutup.addEventListener("click", () => {
    tutup.disabled = true;
    void call("close_window").catch(() => undefined);
  });
  actions.append(tutup);

  const catatan = document.createElement("p");
  catatan.className = "keadaan-saran";
  catatan.textContent = ditahanProgramLain
    ? "If the file is still held, close the program that has it open, then try again."
    : "If you cannot see the other window, quit it from the taskbar, then open Larasan again.";

  box.append(title, siapa, paths, akibat, actions, catatan, status);
}

function renderSites(sites: SiteView[]): void {
  const list = el<HTMLDivElement>("site-list");
  const empty = el<HTMLDivElement>("sites-empty");
  const head = el<HTMLDivElement>("site-head");
  list.innerHTML = "";
  empty.innerHTML = "";
  // Panduan pertama kali berdiri sendiri di antara kepala halaman dan blok
  // Services; setiap penggambaran ulang daftar situs membuangnya dulu, karena
  // keadaan tanpa situs bisa berakhir kapan saja (situs pertama dibuat).
  bersihkanPanduanPertama();

  // Kartu "salinan lain berjalan" menutupi daftar situs. Kepala tabelnya ikut
  // disembunyikan, karena kepala tanpa baris membuat layar terlihat rusak.
  if (konflikInstance) {
    list.classList.add("hidden");
    head.classList.add("hidden");
    empty.classList.add("hidden");
    return;
  }

  // Migrasi data lama yang gagal: daftar situs TIDAK boleh bisa dipakai,
  // karena daftar kosong membuat pengguna mengira situsnya hilang. Panel ini
  // menutupinya sampai pengguna memilih salah satu jalan keluar.
  if (snapshot?.migrasi_gagal) {
    list.classList.add("hidden");
    head.classList.add("hidden");
    empty.classList.add("hidden");
    renderMigrasiGagal();
    updateSummary();
    return;
  }
  el("dashboard-error").classList.add("hidden");

  if (sites.length === 0) {
    list.classList.add("hidden");
    head.classList.add("hidden");
    empty.classList.add("hidden");
    renderFirstRun();
    updateSummary();
    return;
  }

  empty.classList.add("hidden");
  list.classList.remove("hidden");
  head.classList.remove("hidden");

  const needle = siteFilter.trim().toLowerCase();
  const shown = sites.filter((site) => needle === "" || site.name.toLowerCase().includes(needle));

  if (shown.length === 0) {
    const note = document.createElement("p");
    note.className = "site-none";
    note.textContent = `No site matches "${siteFilter.trim()}".`;
    const clear = actionButton("Clear search", () => {
      siteFilter = "";
      const input = el<HTMLInputElement>("site-search");
      input.value = "";
      renderSites(snapshot?.sites ?? []);
    });
    empty.classList.remove("hidden");
    empty.append(note, clear);
    updateSummary();
    return;
  }

  const phpVersion = shortPhpVersion();
  for (const site of shown) {
    const row = document.createElement("div");
    row.className = site.paused ? "site-row site-paused" : "site-row";

    const name = document.createElement("button");
    name.className = "link-btn site-name";
    name.textContent = site.name;
    name.title = `Open the ${site.name} page`;
    name.addEventListener("click", () => openSiteDetail(site.name));
    if (site.paused) {
      const tag = document.createElement("span");
      tag.className = "site-tag";
      tag.textContent = "paused";
      name.appendChild(tag);
    }
    row.appendChild(name);

    const address = document.createElement("button");
    address.className = "link-btn site-address";
    address.textContent = site.url.replace(/^https?:\/\//, "");
    // Alamat dipotong dua baris; alamat penuh tetap terbaca di title.
    address.title = site.url;
    if (site.paused) {
      address.disabled = true;
      address.title = `${site.name} is paused, so the address is not served. Resume it from www > Sites.`;
    } else {
      address.title = `Open ${site.url} in the browser`;
      address.addEventListener("click", () => {
        void call("open_url", { url: site.url }).catch(() => undefined);
      });
    }
    row.appendChild(address);

    const folder = document.createElement("span");
    folder.className = "site-folder";
    folder.textContent = folderLabel(site);
    folder.title = site.root;
    row.appendChild(folder);

    const php = document.createElement("span");
    php.className = "site-php";
    php.textContent = phpVersion;
    php.title = `PHP ${phpVersion} for this site`;
    const problem = siteProblem(site);
    if (problem !== null) {
      // Lencana kecil di kolom PHP: kalimatnya sendiri ada di tooltip dan di
      // panel detail, jadi kolom 52 px tidak perlu melebar dan tata letak
      // baris tidak bergeser.
      php.textContent = "";
      const version = document.createElement("span");
      version.textContent = phpVersion;
      const badge = document.createElement("span");
      badge.className = "site-badge-warn";
      badge.innerHTML = ICONS.warn;
      badge.title = problem;
      badge.setAttribute("aria-label", `PHP problem: ${problem}`);
      php.append(version, badge);
    }
    row.appendChild(php);

    const httpsCell = document.createElement("span");
    httpsCell.className = "site-https";
    if (site.tls) {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.innerHTML = ICONS.lock;
      badge.appendChild(document.createTextNode("On"));
      badge.title = "HTTPS is on for this site";
      httpsCell.appendChild(badge);
    } else {
      const off = document.createElement("span");
      off.className = "site-off";
      off.textContent = "Off";
      httpsCell.appendChild(off);
    }
    row.appendChild(httpsCell);

    const actions = document.createElement("span");
    actions.className = "site-actions";
    const openButton = document.createElement("button");
    openButton.className = "icon-btn site-icon";
    openButton.appendChild(icon("web"));
    openButton.title = `Open ${site.url} in the browser`;
    openButton.setAttribute("aria-label", `Open ${site.name} in the browser`);
    if (site.paused) {
      openButton.disabled = true;
      openButton.title = `${site.name} is paused. Resume it from www > Sites.`;
    } else {
      openButton.addEventListener("click", () => {
        void call("open_url", { url: site.url }).catch(() => undefined);
      });
    }
    const folderButton = document.createElement("button");
    folderButton.className = "icon-btn site-icon";
    folderButton.appendChild(icon("root"));
    folderButton.title = `Open the www folder (this site lives in ${folderLabel(site)})`;
    folderButton.setAttribute("aria-label", `Open the folder of ${site.name}`);
    folderButton.addEventListener("click", () => {
      void call("open_path", { kind: "www" }).catch(() => undefined);
    });
    actions.append(openButton, folderButton);
    row.appendChild(actions);

    list.appendChild(row);
  }
  updateSummary();
}

// Halaman detail satu situs: alamat, aksi, dan kartu folder/PHP/HTTPS.
function openSiteDetail(name: string): void {
  const site = (snapshot?.sites ?? []).find((item) => item.name === name);
  if (!site) {
    return;
  }
  // C23: panel ini dibangun ulang dari snapshot terbaru saat jendela kembali
  // fokus atau status layanan diperbarui, supaya keadaannya tidak beku pada
  // saat panel dibuka.
  panelSegarkanBerikut = () => openSiteDetail(name);
  if (catatanSitus && catatanSitus.name !== name) {
    catatanSitus = null;
  }
  const databases = snapshot?.databases ?? [];
  const access = databases.find((item) => item.engine === "mysql");
  const mysqlRunning = (snapshot?.services ?? []).some((service) => service.id === "mysql" && service.running);

  openPanel("Site", (body) => {
    el("panel-title").textContent = `Sites / ${site.name}`;

    const head = document.createElement("div");
    head.className = "site-detail-head";
    // Remah ini terbaca seperti jalan kembali, jadi ia harus benar-benar jadi
    // jalan kembali: satu klik sama dengan menekan Close.
    const crumb = document.createElement("button");
    crumb.type = "button";
    crumb.className = "site-crumb";
    crumb.textContent = "Sites";
    crumb.title = "Back to all sites";
    crumb.setAttribute("aria-label", "Back to all sites");
    crumb.addEventListener("click", () => closePanel());
    const title = document.createElement("h2");
    title.className = "site-detail-name";
    title.textContent = site.name;
    const address = document.createElement("button");
    address.className = "link-btn site-detail-address";
    address.textContent = site.url.replace(/^https?:\/\//, "");
    if (site.paused) {
      address.disabled = true;
      address.title = `${site.name} is paused. Resume it from www > Sites.`;
    } else {
      address.title = `Open ${site.url} in the browser`;
      address.addEventListener("click", () => {
        void call("open_url", { url: site.url }).catch(() => undefined);
      });
    }

    const actions = document.createElement("div");
    actions.className = "site-detail-actions";
    const openBrowser = document.createElement("button");
    openBrowser.className = "link-btn panel-btn";
    openBrowser.textContent = "Open in browser";
    openBrowser.title = `Open ${site.url} in the browser`;
    openBrowser.disabled = site.paused;
    openBrowser.addEventListener("click", () => {
      void call("open_url", { url: site.url }).catch(() => undefined);
    });
    const openFolder = document.createElement("button");
    openFolder.className = "link-btn panel-btn";
    openFolder.textContent = "Open folder";
    openFolder.title = `Open the www folder (${folderLabel(site)} lives inside it)`;
    openFolder.addEventListener("click", () => {
      void call("open_path", { kind: "www" }).catch(() => undefined);
    });
    actions.append(openBrowser, openFolder, sqlsanAction(access, mysqlRunning));
    const main = document.createElement("div");
    main.className = "site-detail-main";
    main.append(title, address);
    head.append(crumb, main, actions);
    body.appendChild(head);

    // C23: kapan keadaan ini terakhir diperiksa. Panel dibangun ulang saat
    // jendela kembali fokus dan saat status layanan diperbarui, jadi waktu ini
    // berubah dan pengguna tahu angkanya bukan dari berjam-jam lalu.
    const diperiksa = document.createElement("p");
    diperiksa.className = "site-detail-checked";
    diperiksa.textContent = `Checked at ${new Date().toLocaleTimeString("en-GB", { hour12: false })}`;
    body.appendChild(diperiksa);

    // Masalah PHP milik situs ini saja: satu baris peringatan, dan tidak ada
    // apa pun kalau situsnya sehat.
    const tlsWarning = tlsProblem(site);
    if (tlsWarning !== null) {
      const warning = document.createElement("p");
      warning.className = "site-detail-warning";
      warning.setAttribute("role", "status");
      const iconSpan = document.createElement("span");
      iconSpan.className = "site-detail-warning-icon";
      iconSpan.innerHTML = ICONS.warn;
      const textSpan = document.createElement("span");
      textSpan.textContent = tlsWarning;
      warning.append(iconSpan, textSpan);
      body.appendChild(warning);
    }
    const detailProblem = siteProblem(site);
    if (detailProblem !== null) {
      const warning = document.createElement("p");
      warning.className = "site-detail-warning";
      warning.setAttribute("role", "status");
      const iconSpan = document.createElement("span");
      iconSpan.className = "site-detail-warning-icon";
      iconSpan.innerHTML = ICONS.warn;
      const textSpan = document.createElement("span");
      textSpan.textContent = detailProblem;
      warning.append(iconSpan, textSpan);
      body.appendChild(warning);
    }

    const cards = document.createElement("div");
    cards.className = "site-cards";

    const card = (heading: string, value: string, hint: string, extra?: HTMLElement): HTMLDivElement => {
      const box = document.createElement("div");
      box.className = "site-card";
      const label = document.createElement("p");
      label.className = "site-card-label";
      label.textContent = heading;
      const text = document.createElement("p");
      text.className = "site-card-value";
      text.textContent = value;
      const note = document.createElement("p");
      note.className = "site-card-hint";
      note.textContent = hint;
      box.append(label, text, note);
      if (extra) {
        box.appendChild(extra);
      }
      cards.appendChild(box);
      return box;
    };

    card("Folder", folderLabel(site), site.root);

    // Akar dokumen: Laravel disajikan dari public/, situs biasa dari akarnya.
    // Deteksinya otomatis saat situs dibuat, dan pengguna bisa mengubahnya di
    // sini kalau aplikasinya memakai pola lain.
    const docRoot = site.document_root_path ?? site.root;
    const docRootButton = document.createElement("button");
    docRootButton.className = "link-btn panel-btn";
    docRootButton.textContent = "Change...";
    docRootButton.title = "Serve this site from a subfolder, for example public for Laravel";
    docRootButton.addEventListener("click", () => {
      void (async () => {
        const nilai = await askForm(
          "Document root",
          [
            {
              key: "root",
              label: "Folder inside the site folder",
              hint: "Leave empty to serve the site folder itself. Laravel projects usually use public.",
              placeholder: "public",
              // Nilai yang berlaku diisi lebih dulu: kolom kosong menyembunyikan
              // bahwa situs ini sedang disajikan dari public/.
              value: site.document_root ?? "",
              validate: (raw) => {
                const trimmed = raw.trim();
                if (trimmed.split(/[\\/]/).includes("..")) {
                  return "Use a folder inside the site folder.";
                }
                return null;
              },
            },
          ],
          "Save",
        );
        if (!nilai) {
          return;
        }
        const rel = nilai.root.trim();
        // Mengosongkan nilai yang sebelumnya tidak kosong membalik situs untuk
        // menyajikan folder proyeknya (mis. .env dan app/ pada Laravel), jadi
        // akibatnya disebut lebih dulu dan harus diketik ulang.
        if (rel === "" && site.document_root) {
          const konfirmasi = await askForm(
            "Serve the site folder instead?",
            [
              {
                key: "confirm",
                label: "Type root to serve the site folder itself",
                hint: `Right now this site is served from ${site.document_root}/. Serving the site folder itself exposes everything in it over HTTP, including .env, app/ and storage/ on a Laravel project.`,
                validate: (raw) =>
                  raw.trim().toLowerCase() === "root"
                    ? null
                    : "Type root to confirm, or Cancel to keep the current document root.",
              },
            ],
            "Serve the site folder",
          );
          if (!konfirmasi) {
            return;
          }
        }
        try {
          await call("set_site_document_root", {
            name: site.name,
            root: rel === "" ? null : rel,
          });
          banner(
            `Document root for ${site.name} is now ${rel === "" ? "the site folder" : rel + "/"}.`,
            "success",
          );
          await refresh();
        } catch (failure) {
          banner(`Document root not saved: ${String(failure)}`, "error");
        }
      })();
    });
    card(
      "Document root",
      docRoot,
      site.document_root
        ? `Serving the ${site.document_root}/ folder inside the site folder.`
        : "Serving the site folder itself.",
      docRootButton,
    );

    // Port situs: yang tertulis di berkas vhost-nya, bukan yang diminta
    // pengaturan. Kalau berkasnya tidak terbaca, kartu ini berkata "unknown"
    // beserta berkas yang dicoba; angka pengaturan tidak dipakai sebagai
    // pengganti, karena itu bukan keadaan.
    const portWeb = portTerbaca(site.port);
    const portSitus = portSitusTerpakai(site);
    const portHint = portWeb === null
      ? "This backend does not report the port from the site's configuration."
      : portWeb.ports.length === 0
        ? portUnknownText(portWeb)
        : `Read from ${portWeb.berkas[0] ?? "the site's virtual host"}.`;
    card("Port", portSitus === null ? "unknown" : String(portSitus), portHint);
    const portDimintaSitus = site.tls ? snapshot?.settings.https_port : snapshot?.settings.http_port;
    if (portSitus !== null && typeof portDimintaSitus === "number" && portDimintaSitus !== portSitus) {
      const beda = document.createElement("p");
      beda.className = "site-detail-warning";
      beda.setAttribute("role", "status");
      const bedaIcon = document.createElement("span");
      bedaIcon.className = "site-detail-warning-icon";
      bedaIcon.innerHTML = ICONS.warn;
      const bedaText = document.createElement("span");
      bedaText.textContent = `Preferences ask for port ${portDimintaSitus}, but this site's virtual host listens on ${portSitus} (${portWeb?.berkas[0] ?? "its configuration file"}). Larasan uses what the file says.`;
      beda.append(bedaIcon, bedaText);
      body.appendChild(beda);
    }

    // Port FastCGI yang dipakai situs ini untuk PHP: angka yang sama dengan
    // yang tertulis di vhost, bukan port bawaan pengaturan.
    if (site.php) {
      const phpPort = portTerbaca(site.port_php);
      if (phpPort !== null) {
        const nilai = phpPort.ports.length > 0 ? String(phpPort.ports[0]) : "unknown";
        const hint = phpPort.ports.length === 0
          ? portUnknownText(phpPort)
          : `Read from ${phpPort.berkas[0] ?? "the site's virtual host"}.`;
        card("PHP FastCGI port", nilai, hint);
      }
    }

    // WordPress baru menulis .htaccess setelah Settings > Permalinks disimpan
    // sekali. Larasan tidak menulisnya sendiri: WordPress yang membuat, dan
    // dua penulis di berkas yang sama bisa bentrok.
    if (site.butuh_htaccess) {
      const wp = document.createElement("p");
      wp.className = "site-card-hint site-card-hint-wide";
      wp.setAttribute("role", "note");
      wp.textContent =
        "WordPress: open Settings > Permalinks and save once. That writes .htaccess so your links stop looking like ?p=123.";
      cards.appendChild(wp);
    }
    // Composer bergantung pada PHP, jadi tombolnya menempel di kartu PHP dan
    // tampil sebagai aksi kedua, bukan aksi utama halaman.
    const composerBox = document.createElement("div");
    composerBox.className = "composer-actions";
    const composerStatus = document.createElement("p");
    composerStatus.className = "site-card-hint composer-status hidden";
    // Versi Composer yang akan dipakai dibaca dari backend, bukan ditebak dari
    // urutan daftar di UI: yang dilaporkan adalah composer.phar yang benar-benar
    // ada di folder komponen.
    const composerVersi = document.createElement("p");
    composerVersi.className = "site-card-hint composer-version";
    composerVersi.textContent = "Checking which Composer version is installed...";
    void (async () => {
      try {
        const versi = await call<string | null>("composer_terpasang", {});
        composerVersi.textContent =
          versi === null || versi === ""
            ? "Composer is not installed yet. Install it in Tools > Components..., then these buttons work."
            : `Composer ${versi} is installed and runs with this site's PHP version.`;
      } catch {
        composerVersi.textContent =
          "The installed Composer version could not be read. The buttons below still try to run it.";
      }
    })();
    const composerButtons: HTMLButtonElement[] = [];
    const runComposer = (action: "install" | "update"): void => {
      void (async () => {
        for (const button of composerButtons) {
          button.disabled = true;
        }
        composerStatus.classList.remove("hidden");
        composerStatus.textContent = `Running composer ${action}...`;
        try {
          const report = await call<ComposerReport>("composer_run", {
            name: site.name,
            action,
          });
          const where = `Output: ${report.log_path}`;
          if (report.success) {
            // Composer dijalankan dengan --no-scripts, jadi skrip proyek tidak
            // ikut berjalan. Tanpa kalimat ini pengguna mengira semuanya sudah
            // dijalankan, padahal sebagian dilewati.
            // Kalau catatannya gagal ditulis ke log, kalimat ini tidak boleh
            // menunjuk log: tidak ada catatan di sana. Alasannya disebut di
            // sini, bukan dihilangkan.
            const skrip =
              report.note_written === false
                ? "Project scripts (post-install-cmd, post-update-cmd) were skipped because Larasan runs as Administrator. The note about it could not be written to the log, so this message is the explanation."
                : "Project scripts (post-install-cmd, post-update-cmd) were skipped; the log says why (the note at the start of this run).";
            composerStatus.textContent = `Composer ${report.action} finished. ${skrip} ${where}`;
            banner(`Composer ${report.action} finished for ${site.name}. ${skrip} ${where}`, "success", report.log_path);
          } else {
            const code = report.exit_code === null ? "" : ` (exit code ${report.exit_code})`;
            composerStatus.textContent = `Composer ${report.action} failed${code}. ${where}`;
            banner(
              `Composer ${report.action} failed for ${site.name}${code}. ${where}`,
              "error",
              report.log_path,
            );
          }
          // Jalan ke log: berkasnya ada di folder logs, dan itulah yang bisa
          // dibuka dari sini; nama berkasnya sudah disebut di atas.
          if (!composerStatus.querySelector(".composer-log")) {
            const openLogs = document.createElement("button");
            openLogs.className = "link-btn composer-log";
            openLogs.textContent = "Open logs folder";
            openLogs.title = `Open the folder that holds ${report.log_path}`;
            openLogs.addEventListener("click", () => {
              // call() sudah menampilkan alasan penolakan di banner; catch ini
              // hanya meredam rejection supaya tidak muncul sebagai galat tak
              // tertangani. Tidak ada pesan yang disembunyikan.
              void call("open_path", { kind: "logs" }).catch(() => {
                /* call() already showed the reason in the banner */
              });
            });
            composerStatus.appendChild(document.createTextNode(" "));
            composerStatus.appendChild(openLogs);
          }
        } catch {
          // Penolakan backend (belum terpasang, tidak ada composer.json, PHP
          // belum ada) tampil apa adanya lewat call().
          composerStatus.textContent = `Composer ${action} was not run.`;
        } finally {
          for (const button of composerButtons) {
            button.disabled = false;
          }
        }
      })();
    };
    // Kalimat versi ditaruh sebelum tombolnya: itu keterangan yang dibaca
    // lebih dulu, dan tombol yang tidak bisa jalan karena Composer belum
    // terpasang jadi masuk akal.
    composerBox.appendChild(composerVersi);
    for (const [label, action] of [
      ["Composer install", "install"],
      ["Composer update", "update"],
    ] as Array<[string, "install" | "update"]>) {
      const button = actionButton(label, () => runComposer(action));
      // Gaya tombol yang sama dengan tombol lain di kartu ini; tanpa ini
      // keduanya tampil sebagai teks biasa dan pengguna mengira bukan tombol.
      button.classList.add("panel-btn");
      button.title = `Run composer ${action} in this site folder; the output goes to the site log`;
      composerButtons.push(button);
      composerBox.appendChild(button);
    }
    composerBox.appendChild(composerStatus);

    // Pengalih versi PHP per situs. Daftar versinya dari backend (komponen PHP
    // yang terpasang), bukan dikarang di UI. Perintahnya `set_site_php` yang
    // sudah ada: ia menulis ulang vhost situs ini, lalu mengembalikan laporan
    // sinkronisasi. Sesudah berhasil, kartu langsung menyebut versi barunya.
    const phpPickerBox = document.createElement("div");
    phpPickerBox.className = "site-php-picker";
    const phpPickerLabel = document.createElement("label");
    phpPickerLabel.textContent = "PHP version";
    const phpPicker = document.createElement("select");
    phpPicker.setAttribute("aria-label", `PHP version for ${site.name}`);
    const phpTerpasang = snapshot?.components.find((component) => component.id === "php")?.installed ?? [];
    for (const versi of phpTerpasang) {
      const opsi = document.createElement("option");
      opsi.value = versi;
      opsi.textContent = `PHP ${versi}`;
      phpPicker.appendChild(opsi);
    }
    const phpSekarang = site.php_version ?? shortPhpVersion();
    if (phpTerpasang.includes(phpSekarang)) {
      phpPicker.value = phpSekarang;
    }
    const phpPickerStatus = document.createElement("p");
    phpPickerStatus.className = "site-card-hint php-picker-status";
    phpPickerStatus.textContent = `This site runs PHP ${phpSekarang}.`;
    phpPicker.disabled = phpTerpasang.length === 0;
    phpPicker.addEventListener("change", () => {
      const versiBaru = phpPicker.value;
      phpPicker.disabled = true;
      phpPickerStatus.textContent = `Switching ${site.name} to PHP ${versiBaru}...`;
      void (async () => {
        try {
          await call("set_site_php", { name: site.name, version: versiBaru });
          if (phpCardValue) {
            phpCardValue.textContent = shortPhpVersion(versiBaru);
          }
          phpPickerStatus.textContent = `This site now runs PHP ${versiBaru}. The vhost for ${site.name} was rewritten to use it.`;
          banner(`${site.name} now runs PHP ${versiBaru}.`, "success");
        } catch {
          // call() sudah menampilkan alasan penolakan di banner; pilihan
          // dikembalikan ke versi yang masih berlaku supaya layar tidak
          // menjanjikan versi yang tidak terpasang.
          phpPicker.value = phpSekarang;
          if (phpCardValue) {
            phpCardValue.textContent = shortPhpVersion(phpSekarang);
          }
          phpPickerStatus.textContent = `This site still runs PHP ${phpSekarang}.`;
        } finally {
          phpPicker.disabled = phpTerpasang.length === 0;
        }
      })();
    });
    phpPickerBox.append(phpPickerLabel, phpPicker, phpPickerStatus);
    // Kepala kartu memakai versi yang berlaku untuk SITUS INI, bukan versi
    // global: dulu angka besar tetap "8.3" sesudah situs diganti ke 8.2, jadi
    // satu kartu menyebut dua versi berbeda.
    const phpCard = card(
      "PHP",
      shortPhpVersion(phpSekarang),
      "PHP version for this site.",
      composerBox,
    );
    const phpCardValue = phpCard.querySelector(".site-card-value");
    composerBox.insertBefore(phpPickerBox, composerBox.firstChild);

    // Tautan publik per situs. Satu tunnel ngrok hanya menunjuk satu situs,
    // jadi kartu ini menjawab dua hal sekaligus: situs ini yang bisa diakses
    // dari internet atau bukan, dan lewat tautan apa.
    const publikBox = document.createElement("div");
    publikBox.className = "ngrok-site";
    const publikStatus = document.createElement("p");
    publikStatus.className = "site-card-hint ngrok-site-status";
    publikStatus.textContent = "Checking the ngrok tunnel...";
    const publikLink = document.createElement("a");
    publikLink.className = "ngrok-site-link hidden";
    publikLink.target = "_blank";
    publikLink.rel = "noreferrer";
    const publikTombol = actionButton("Expose with ngrok", () => {
      publikTombol.disabled = true;
      publikStatus.textContent = "Starting the ngrok tunnel for this site...";
      void (async () => {
        try {
          const tunnel = await call<{ site: string; host: string; replaced: string | null }>(
            "ngrok_start_situs",
            { name: site.name },
          );
          const ganti = tunnel.replaced
            ? ` ${tunnel.replaced} was exposed before and its tunnel is now replaced.`
            : "";
          banner(`ngrok now exposes ${tunnel.site} at ${tunnel.host}.${ganti}`, "success");
          // ngrok butuh beberapa detik sebelum URL-nya muncul di log.
          let url: string | null = null;
          for (let coba = 0; coba < 4 && url === null; coba += 1) {
            await new Promise((resolve) => setTimeout(resolve, 700));
            url = await call<string | null>("ngrok_url").catch(() => null);
          }
          tampilkanPublik(site.name, url);
        } catch (error) {
          publikStatus.textContent = `The ngrok tunnel could not be started: ${String(error)}`;
        } finally {
          publikTombol.disabled = false;
        }
      })();
    });
    // Tombol di kartu ini memakai gaya tombol yang sama dengan tombol lain di
    // layar ini (panel-btn); tanpa itu keduanya tampil sebagai teks biasa.
    publikTombol.classList.add("panel-btn");
    // Salin selalu membaca keadaan sekarang, bukan tautan yang tersimpan di
    // layar: tautan mati yang terkirim ke klien lebih mahal daripada satu
    // panggilan tambahan.
    const publikSalin = actionButton("Copy link", () => {
      void (async () => {
        const situs = await call<string | null>("ngrok_situs").catch(() => null);
        const url = situs === site.name ? await call<string | null>("ngrok_url").catch(() => null) : null;
        tampilkanPublik(situs, url);
        if (situs === site.name && url) {
          try {
            await navigator.clipboard.writeText(url);
            banner(`Public link for ${site.name} copied: ${url}`, "success");
          } catch {
            banner(`The link could not be copied: ${url}`, "error");
          }
          return;
        }
        const pesan =
          situs === null || situs === ""
            ? `The ngrok tunnel is not running, so ${site.name} has no public link to share.`
            : `The ngrok tunnel currently exposes ${situs}, not ${site.name}, so there is no public link for ${site.name} to share.`;
        try {
          await navigator.clipboard.writeText(pesan);
          banner(pesan, "info");
        } catch {
          banner(`${pesan} (It could not be copied either.)`, "error");
        }
      })();
    });
    publikSalin.classList.add("panel-btn");
    const tampilkanPublik = (situs: string | null, url: string | null): void => {
      const iniSitusIni = situs === site.name;
      publikLink.classList.toggle("hidden", !(iniSitusIni && url));
      if (iniSitusIni && url) {
        publikLink.textContent = url;
        publikLink.href = url;
        publikStatus.textContent = "This site is reachable from the internet:";
      } else if (situs === null || situs === "") {
        publikStatus.textContent = "Not exposed. No ngrok tunnel is running.";
      } else {
        publikStatus.textContent = `Not exposed. The ngrok tunnel currently exposes ${situs}.`;
      }
    };
    publikBox.append(publikTombol, publikSalin, publikStatus, publikLink);
    void (async () => {
      const situs = await call<string | null>("ngrok_situs").catch(() => null);
      const url = situs === site.name ? await call<string | null>("ngrok_url").catch(() => null) : null;
      tampilkanPublik(situs, url);
    })();
    card(
      "Public link",
      "Reachable from the internet through ngrok",
      "One tunnel exposes one site. Starting it here replaces a tunnel that exposes another site.",
      publikBox,
    );

    const httpsBox = document.createElement("div");
    httpsBox.className = "site-card";
    const httpsLabel = document.createElement("p");
    httpsLabel.className = "site-card-label";
    httpsLabel.textContent = "HTTPS";
    const httpsValue = document.createElement("p");
    httpsValue.className = "site-card-value";
    // Keadaan bermasalah tidak boleh dimulai dengan kata "On" sendirian:
    // pembaca menangkap "On" lebih dulu daripada masalahnya. Kalimat masalahnya
    // yang memimpin, tanpa lencana "On" di sebelahnya.
    const tlsMasalah = tlsProblem(site);
    if (site.tls && tlsMasalah) {
      httpsValue.classList.add("site-card-problem");
      httpsValue.textContent = tlsMasalah;
      httpsValue.setAttribute("role", "alert");
    } else if (site.tls) {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.innerHTML = ICONS.lock;
      badge.appendChild(document.createTextNode("On"));
      httpsValue.appendChild(badge);
    } else {
      httpsValue.textContent = "Off";
    }
    const httpsHint = document.createElement("p");
    httpsHint.className = "site-card-hint";
    // Kalau backend melaporkan masalah sertifikat, kartu ini TIDAK boleh
    // menulis "trusted": kalimat itu salah dan pengguna mempercayainya. Kalimat
    // masalahnya sudah memimpin di baris nilai, jadi keterangan di sini kosong.
    httpsHint.textContent = site.tls
      ? (tlsMasalah ? "" : "The local certificate is trusted by Windows.")
      : "Turn it on to get a local certificate for this site.";
    httpsBox.append(httpsLabel, httpsValue, httpsHint);
    if (!site.tls) {
      const enable = document.createElement("button");
      enable.className = "link-btn panel-btn";
      enable.textContent = "Enable HTTPS";
      enable.addEventListener("click", () => {
        void (async () => {
          enable.disabled = true;
          try {
            await call("make_cert", { name: site.name });
            banner(`HTTPS enabled for ${site.name}.`, "success");
            await refresh();
            if (panelIs(`Sites / ${site.name}`)) {
              openSiteDetail(site.name);
            }
          } catch {
            enable.disabled = false;
          }
        })();
      });
      httpsBox.appendChild(enable);
    }
    cards.appendChild(httpsBox);
    body.appendChild(cards);

    // Berkas dan catatan situs. Keduanya membaca satu folder situs lewat
    // list_site_files / read_site_notes; tidak ada kolom yang tidak dikirim
    // backend. Di jendela sempit keduanya menumpuk, Berkas lebih dulu.
    const columns = document.createElement("div");
    columns.className = "site-detail-columns";

    const filesBox = document.createElement("section");
    filesBox.className = "site-card site-detail-card";
    const filesLabel = document.createElement("p");
    filesLabel.className = "site-card-label";
    filesLabel.textContent = "Files";
    const filesHint = document.createElement("p");
    filesHint.className = "site-card-hint";
    filesHint.textContent = `One level of ${folderLabel(site)}, sorted by name.`;
    const filesList = document.createElement("div");
    filesList.className = "site-files";
    filesList.textContent = "Reading the folder...";
    filesBox.append(filesLabel, filesHint, filesList);

    void (async () => {
      try {
        const entries = await invoke<SiteFileEntry[]>("list_site_files", { name: site.name });
        const list = Array.isArray(entries) ? entries : [];
        filesList.innerHTML = "";
        if (list.length === 0) {
          filesList.textContent = "This folder is empty.";
          return;
        }
        for (const entry of list) {
          const row = document.createElement("div");
          row.className = entry.is_dir ? "site-file is-folder" : "site-file";
          const nameCell = document.createElement("span");
          nameCell.className = "site-file-name";
          nameCell.textContent = entry.is_dir ? `${entry.name}/` : entry.name;
          nameCell.title = entry.is_dir ? `${entry.name} is a folder` : entry.name;
          const sizeCell = document.createElement("span");
          sizeCell.className = "site-file-size";
          sizeCell.textContent = entry.is_dir ? "folder" : bytesLabel(entry.byte_size);
          const timeCell = document.createElement("span");
          timeCell.className = "site-file-time";
          // Waktu ubah dalam bentuk pendek supaya tidak membungkus jadi dua
          // baris di kolom sempit; entri tanpa waktu dibiarkan kosong.
          timeCell.textContent = entry.modified_at > 0 ? shortTime(entry.modified_at) : "";
          row.append(nameCell, sizeCell, timeCell);
          filesList.appendChild(row);
        }
      } catch (error) {
        filesList.textContent = `Larasan could not read ${folderLabel(site)}: ${String(error)}`;
      }
    })();

    const notesBox = document.createElement("section");
    notesBox.className = "site-card site-detail-card";
    const notesLabel = document.createElement("p");
    notesLabel.className = "site-card-label";
    notesLabel.textContent = "Notes";
    const notesHint = document.createElement("p");
    notesHint.className = "site-card-hint";
    notesHint.textContent = `Saved in .larasan-notes.txt inside ${folderLabel(site)}.`;
    const notesInput = document.createElement("textarea");
    notesInput.className = "site-notes";
    notesInput.rows = 6;
    notesInput.placeholder = "Notes for this site";
    notesInput.setAttribute("aria-label", "Site notes");
    const notesActions = document.createElement("div");
    notesActions.className = "site-notes-actions";
    const saveNotes = document.createElement("button");
    saveNotes.className = "link-btn panel-btn primary";
    saveNotes.textContent = "Save notes";
    saveNotes.disabled = true;
    const notesStatus = document.createElement("span");
    notesStatus.className = "site-card-hint site-notes-status";
    notesStatus.textContent = "Reading the notes...";
    notesActions.append(saveNotes, notesStatus);
    notesBox.append(notesLabel, notesHint, notesInput, notesActions);

    // Catatan yang belum pernah ditulis berarti kosong, bukan galat. Berkasnya
    // hanya dibaca sekali per panel; penyegaran memakai simpanan di atas.
    // Status di sebelah tombol menyebut keadaan yang sesungguhnya: "Saved
    // HH:MM" sesudah simpan berhasil, dan "Unsaved changes" selama isi kotak
    // berbeda dari teks yang terakhir tersimpan.
    let stempelTersimpan = "";
    const tampilkanStatus = (): void => {
      const tersimpan = catatanSitus?.tersimpan ?? "";
      const kotor = notesInput.value !== tersimpan;
      notesStatus.textContent = kotor ? "Unsaved changes" : stempelTersimpan;
    };
    notesInput.addEventListener("input", () => {
      // Draf disimpan sambil mengetik. Panel ini dibangun ulang saat jendela
      // kembali fokus dan saat status layanan diperbarui, bukan hanya saat
      // Close: tanpa draf, ketikan di tengah kalimat hilang tanpa peringatan.
      if (catatanSitus && catatanSitus.name === site.name) {
        catatanSitus.text = notesInput.value;
        catatanSitus.sudahDibaca = true;
      } else {
        catatanSitus = {
          name: site.name,
          text: notesInput.value,
          sudahDibaca: true,
          tersimpan: null,
        };
      }
      tampilkanStatus();
    });

    const simpanan = catatanSitus && catatanSitus.name === site.name ? catatanSitus : null;
    if (simpanan && simpanan.sudahDibaca) {
      notesInput.value = simpanan.text;
      notesStatus.textContent = "";
      tampilkanStatus();
      saveNotes.disabled = false;
    } else {
      void (async () => {
        try {
          const text = await invoke<string>("read_site_notes", { name: site.name });
          notesInput.value = typeof text === "string" ? text : "";
          notesStatus.textContent = "";
          catatanSitus = {
            name: site.name,
            text: notesInput.value,
            sudahDibaca: true,
            tersimpan: notesInput.value,
          };
        } catch (error) {
          notesStatus.textContent = `Larasan could not read the notes: ${String(error)}`;
        } finally {
          saveNotes.disabled = false;
        }
      })();
    }

    saveNotes.addEventListener("click", () => {
      void (async () => {
        saveNotes.disabled = true;
        notesStatus.textContent = "Saving...";
        try {
          await call("write_site_notes", { name: site.name, text: notesInput.value });
          const now = new Date();
          const stamp = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
          stempelTersimpan = `Saved ${stamp}`;
          catatanSitus = {
            name: site.name,
            text: notesInput.value,
            sudahDibaca: true,
            tersimpan: notesInput.value,
          };
          notesStatus.textContent = stempelTersimpan;
        } catch {
          // call() menampilkan pesan backend apa adanya, termasuk penolakan
          // karena catatan lebih dari 1 MB.
          notesStatus.textContent = "Not saved.";
        } finally {
          saveNotes.disabled = false;
        }
      })();
    });

    columns.append(filesBox, notesBox);
    body.appendChild(columns);

    // Deploy: apa yang akan rusak di hosting Linux, lalu satu zip untuk
    // diunggah. Semua keputusan berkas ada di backend (berkas mana yang tidak
    // ikut, batas ukuran, symlink); kartu ini hanya memanggil dan menampilkan
    // hasilnya apa adanya.
    const deployBox = document.createElement("section");
    deployBox.className = "site-card site-detail-card";
    const deployLabel = document.createElement("p");
    deployLabel.className = "site-card-label";
    deployLabel.textContent = "Deploy";
    const deployHint = document.createElement("p");
    deployHint.className = "site-card-hint";
    deployHint.textContent =
      "Check what breaks on a Linux host, then build a zip with the site files and a cleaned database dump.";
    const liveInput = document.createElement("input");
    liveInput.className = "site-deploy-input";
    liveInput.type = "text";
    liveInput.placeholder = "https://example.com";
    liveInput.setAttribute("aria-label", "Live address");
    const sqlInput = document.createElement("input");
    sqlInput.className = "site-deploy-input";
    sqlInput.type = "text";
    sqlInput.placeholder = "Database dump inside the site folder (optional)";
    sqlInput.setAttribute("aria-label", "Database dump");
    const deployActions = document.createElement("div");
    deployActions.className = "site-deploy-actions";
    const cekButton = document.createElement("button");
    cekButton.className = "link-btn panel-btn";
    cekButton.textContent = "Check for Linux";
    const paketButton = document.createElement("button");
    paketButton.className = "link-btn panel-btn";
    paketButton.textContent = "Build package";
    // Tanpa alamat hosting paket tidak bisa dibuat: alamat itu yang mengganti
    // alamat lokal di dump, jadi tombolnya mati sampai kolomnya diisi.
    paketButton.disabled = true;
    const deployStatus = document.createElement("p");
    deployStatus.className = "site-card-hint site-deploy-status";
    deployStatus.textContent = "";
    const deployList = document.createElement("div");
    deployList.className = "site-files site-deploy-list";
    deployActions.append(cekButton, paketButton);
    deployBox.append(
      deployLabel,
      deployHint,
      liveInput,
      sqlInput,
      deployActions,
      deployStatus,
      deployList,
    );
    body.appendChild(deployBox);

    liveInput.addEventListener("input", () => {
      paketButton.disabled = liveInput.value.trim() === "";
    });

    cekButton.addEventListener("click", () => {
      void (async () => {
        cekButton.disabled = true;
        deployStatus.textContent = "Checking the file references...";
        deployList.innerHTML = "";
        try {
          const laporan = await call<CekLinuxLaporan>("cek_linux", { name: site.name });
          const temuan = Array.isArray(laporan?.temuan) ? laporan.temuan : [];
          const diperiksa = laporan?.berkas_diperiksa ?? 0;
          deployStatus.textContent =
            temuan.length === 0
              ? `No case mismatch in ${diperiksa} file(s).`
              : `${temuan.length} reference(s) do not match the case on disk in ${diperiksa} file(s).`;
          for (const temuanSatu of temuan) {
            const row = document.createElement("div");
            row.className = "site-file is-warning";
            const where = document.createElement("span");
            where.className = "site-file-name";
            where.textContent = `${temuanSatu.berkas}:${temuanSatu.baris}`;
            const detail = document.createElement("span");
            detail.className = "site-file-size";
            detail.textContent = `${temuanSatu.rujukan} -> ${temuanSatu.ejaan_disk}`;
            row.append(where, detail);
            deployList.appendChild(row);
          }
        } catch {
          // call() sudah menampilkan pesan backend di banner.
          deployStatus.textContent = "The check could not run.";
        } finally {
          cekButton.disabled = false;
        }
      })();
    });

    paketButton.addEventListener("click", () => {
      void (async () => {
        paketButton.disabled = true;
        deployStatus.textContent = "Building the package...";
        const sql = sqlInput.value.trim();
        try {
          const laporan = await call<PaketHostingLaporan>("paket_hosting", {
            name: site.name,
            urlLive: liveInput.value.trim(),
            sql: sql === "" ? null : sql,
          });
          const bagian = [`${laporan.berkas} file(s)`];
          if (laporan.dilewati > 0) {
            bagian.push(`${laporan.dilewati} left out`);
          }
          if (laporan.sql) {
            bagian.push(`database.sql, ${laporan.penggantian} address(es) replaced`);
          }
          deployStatus.textContent = `${bagian.join(", ")}: ${laporan.zip}`;
          banner(`Hosting package built: ${laporan.zip}`, "success");
        } catch {
          deployStatus.textContent = "The package could not be built.";
        } finally {
          paketButton.disabled = liveInput.value.trim() === "";
        }
      })();
    });

    // Proses dari Procfile situs ini. Situs tanpa Procfile tidak mendapat
    // bagian ini sama sekali, bukan bagian kosong.
    const processes = document.createElement("section");
    processes.className = "site-card site-detail-card site-processes hidden";
    const processLabel = document.createElement("p");
    processLabel.className = "site-card-label";
    processLabel.textContent = "Processes";
    const processHint = document.createElement("p");
    processHint.className = "site-card-hint";
    processHint.textContent = "Started from the Procfile in this site folder.";
    const processList = document.createElement("div");
    processList.className = "site-process-list";
    processes.append(processLabel, processHint, processList);
    body.appendChild(processes);

    const loadProcesses = async (): Promise<void> => {
      try {
        const entries = await invoke<SiteServiceEntry[]>("list_site_services", { name: site.name });
        const list = Array.isArray(entries) ? entries : [];
        processList.innerHTML = "";
        if (list.length === 0) {
          processes.classList.add("hidden");
          return;
        }
        processes.classList.remove("hidden");
        for (const entry of list) {
          const row = document.createElement("div");
          row.className = entry.running ? "site-process is-running" : "site-process";
          const nameCell = document.createElement("span");
          nameCell.className = "site-process-name";
          nameCell.textContent = entry.name;
          const commandCell = document.createElement("span");
          commandCell.className = "site-process-command";
          commandCell.textContent = entry.command;
          commandCell.title = entry.command;
          const stateCell = document.createElement("span");
          stateCell.className = "site-process-state";
          stateCell.textContent = entry.running ? "running" : "stopped";
          const action = actionButton(entry.running ? "Stop" : "Start", () => {
            void (async () => {
              action.disabled = true;
              try {
                const report = await call<ActionReport>(
                  entry.running ? "stop_site_service" : "start_site_service",
                  { name: site.name, service: entry.name },
                );
                const text = reportText(report, entry.running ? "stopped" : "started");
                if (text) {
                  banner(text, report.failed.length ? "error" : "success");
                }
              } catch {
                // call() sudah menampilkan galatnya apa adanya.
              }
              await loadProcesses();
            })();
          });
          action.title = entry.running
            ? `Stop ${entry.name} (${entry.command})`
            : `Start ${entry.name} (${entry.command})`;
          // Log proses ini. Berkasnya log situs (proses Procfile menulis ke
          // sana), dan backend yang tahu namanya - UI tidak menyusun jalur.
          const logPre = document.createElement("pre");
          logPre.className = "site-process-log hidden";
          const logButton = actionButton("Log", () => {
            void (async () => {
              logButton.disabled = true;
              try {
                const baris = await call<string[]>("tail_log", {
                  service: entry.id,
                  lines: 40,
                });
                logPre.textContent = baris.length
                  ? baris.join("\n")
                  : "The log for this process is still empty.";
              } catch {
                logPre.textContent = `The log for ${entry.name} could not be read.`;
              } finally {
                logPre.classList.remove("hidden");
                logButton.disabled = false;
              }
            })();
          });
          logButton.title = `Show the last lines this process wrote`;
          // Dua tombol dibungkus satu wadah: baris proses harus tetap satu
          // baris setinggi 26 px, dan tombol kedua yang berdiri sendiri membuat
          // barisnya membungkus.
          const actionsCell = document.createElement("span");
          actionsCell.className = "site-process-actions";
          actionsCell.append(logButton, action);
          row.append(nameCell, commandCell, stateCell, actionsCell);
          processList.appendChild(row);
          processList.appendChild(logPre);
        }
      } catch (error) {
        // Situs tanpa Procfile bukan galat; galat lain tetap dikatakan.
        processList.textContent = `Larasan could not read the Procfile of ${site.name}: ${String(error)}`;
        processes.classList.remove("hidden");
      }
    };
    void loadProcesses();
  });
}

// ---------------------------------------------------------------- situs baru

// Satu dialog untuk semua langkah membuat situs: folder, TLD, sertifikat,
// vhost, hosts, lalu peramban. Tiap langkah tampil apa adanya, termasuk yang
// gagal, supaya pengguna tahu bagian mana yang belum jadi.
function openNewSite(): void {
  const current = snapshot?.settings;
  if (!current) {
    return;
  }
  const settings = current;
  const dialog = el<HTMLDialogElement>("dialog");
  const form = el<HTMLFormElement>("dialog-form");
  const body = el<HTMLDivElement>("dialog-body");
  const ok = el<HTMLButtonElement>("dialog-ok");
  const cancel = el<HTMLButtonElement>("dialog-cancel");
  if (dialog.open) {
    dialog.close("cancel");
  }
  el("dialog-title").textContent = "New site";
  ok.textContent = "Create site";
  ok.disabled = false;
  body.innerHTML = "";

  const row = (label: string, hint?: string): HTMLDivElement => {
    const wrap = document.createElement("div");
    wrap.className = "dialog-row";
    const text = document.createElement("label");
    text.appendChild(document.createTextNode(label));
    wrap.appendChild(text);
    if (hint) {
      const note = document.createElement("span");
      note.className = "field-hint";
      note.textContent = hint;
      wrap.appendChild(note);
    }
    body.appendChild(wrap);
    return wrap;
  };

  const nameRow = row("Site name", "Lowercase letters, digits and hyphens. The folder www/<name> is created for you.");
  const nameInput = document.createElement("input");
  nameInput.type = "text";
  nameInput.name = "name";
  nameInput.spellcheck = false;
  nameInput.autocomplete = "off";
  nameInput.placeholder = "toko-online";
  // C09: tidak memakai `required`. Dengan atribut itu peramban menahan
  // pengiriman formulir dan menampilkan pesannya sendiri, sehingga validasi
  // aplikasi (yang menyebut aturan nama situs) tidak pernah berjalan.
  nameInput.required = false;
  nameRow.querySelector("label")?.appendChild(nameInput);

  const tldRow = row("Domain ending (TLD)", `Sites open as <name>.<tld>. The same TLD is used for every site.`);
  const tldInput = document.createElement("input");
  tldInput.type = "text";
  tldInput.name = "tld";
  tldInput.spellcheck = false;
  tldInput.autocomplete = "off";
  tldInput.value = settings.tld;
  tldRow.querySelector("label")?.appendChild(tldInput);

  const info = document.createElement("div");
  info.className = "dialog-info";
  const folderLine = document.createElement("p");
  const phpLine = document.createElement("p");
  const addressLine = document.createElement("p");
  info.append(folderLine, phpLine, addressLine);
  body.appendChild(info);

  const httpsRow = document.createElement("label");
  httpsRow.className = "dialog-check";
  const https = document.createElement("input");
  https.type = "checkbox";
  https.name = "https";
  httpsRow.append(https, document.createTextNode("Create an HTTPS certificate for this site"));
  body.appendChild(httpsRow);

  const steps = document.createElement("ol");
  steps.className = "steps hidden";
  body.appendChild(steps);

  const error = document.createElement("p");
  error.className = "dialog-error hidden";
  error.setAttribute("role", "alert");
  body.appendChild(error);

  const nameError = document.createElement("span");
  nameError.className = "field-error";
  nameError.setAttribute("role", "alert");
  nameRow.appendChild(nameError);
  const tldError = document.createElement("span");
  tldError.className = "field-error";
  tldError.setAttribute("role", "alert");
  tldRow.appendChild(tldError);

  const nameProblem = (raw: string): string | null => {
    const value = raw.trim();
    if (value === "") {
      return "Enter a site name.";
    }
    if (!/^[a-z0-9][a-z0-9-]*$/.test(value)) {
      return "Use lowercase letters, digits and hyphens, without dots.";
    }
    if (value.endsWith("-")) {
      return "Do not end with a hyphen.";
    }
    if ((snapshot?.sites ?? []).some((site) => site.name.toLowerCase() === value)) {
      return "A site with this name already exists.";
    }
    return null;
  };

  const tldProblem = (raw: string): string | null => {
    const value = raw.trim();
    if (value === "") {
      return "Enter a domain ending such as test.";
    }
    if (!/^[a-z0-9][a-z0-9-]*$/.test(value)) {
      return "Use lowercase letters, digits and hyphens, without dots.";
    }
    if (value.endsWith("-")) {
      return "Do not end with a hyphen.";
    }
    return null;
  };

  const refreshInfo = (): void => {
    const name = nameInput.value.trim();
    const tld = tldInput.value.trim();
    folderLine.textContent = `Folder: www/${name || "..."}`;
    phpLine.textContent = `PHP: ${shortPhpVersion()} (the installed version)`;
    addressLine.textContent = `Address: ${siteUrlFor(name || "<name>", tld || settings.tld, https.checked).replace(/^https?:\/\//, "")}`;
    const nameIssue = nameProblem(nameInput.value);
    const tldIssue = tldProblem(tldInput.value);
    nameError.textContent = nameInput.value === "" ? "" : nameIssue ?? "";
    tldError.textContent = tldIssue !== null && tldInput.value !== settings.tld ? tldIssue : "";
    // C09: tombol tidak dinonaktifkan. Tombol mati tanpa penjelasan membuat
    // pengguna tidak tahu apa yang salah, dan peramban tidak boleh yang
    // menjawab: validasi aplikasi yang menyebut aturan nama situs dijalankan
    // saat tombol ditekan.
    ok.disabled = false;
  };

  nameInput.addEventListener("input", refreshInfo);
  tldInput.addEventListener("input", refreshInfo);
  https.addEventListener("change", refreshInfo);

  refreshInfo();
  nameInput.focus();

  let settled = false;
  const finish = (): void => {
    if (settled) {
      return;
    }
    settled = true;
    form.removeEventListener("submit", onSubmit);
    cancel.removeEventListener("click", onCancel);
    dialog.removeEventListener("cancel", onCancel);
    if (dialog.open) {
      dialog.close("ok");
    }
  };

  function onCancel(): void {
    if (settled) {
      return;
    }
    settled = true;
    form.removeEventListener("submit", onSubmit);
    cancel.removeEventListener("click", onCancel);
    dialog.removeEventListener("cancel", onCancel);
    if (dialog.open) {
      dialog.close("cancel");
    }
  }

  const stepList = [
    ["folder", "Create the folder www/<name>"],
    ["tld", "Save the TLD"],
    ["cert", "Create the HTTPS certificate"],
    ["sync", "Write the vhost files and update the hosts file"],
    ["open", "Open the site in the browser"],
  ] as const;

  const buildSteps = (): Map<string, HTMLLIElement> => {
    steps.innerHTML = "";
    const map = new Map<string, HTMLLIElement>();
    for (const [key, label] of stepList) {
      const item = document.createElement("li");
      item.dataset.state = "pending";
      item.textContent = label;
      steps.appendChild(item);
      map.set(key, item);
    }
    return map;
  };

  async function onSubmit(event: Event): Promise<void> {
    event.preventDefault();
    const name = nameInput.value.trim();
    const tld = tldInput.value.trim();
    const nameIssue = nameProblem(name);
    const tldIssue = tldProblem(tld);
    nameError.textContent = nameIssue ?? "";
    tldError.textContent = tldIssue ?? "";
    if (nameIssue !== null || tldIssue !== null) {
      return;
    }

    ok.disabled = true;
    cancel.disabled = true;
    nameInput.disabled = true;
    tldInput.disabled = true;
    https.disabled = true;
    error.classList.add("hidden");
    steps.classList.remove("hidden");
    const items = buildSteps();

    const runStep = async (key: string, work: () => Promise<unknown>): Promise<void> => {
      const item = items.get(key);
      if (item) {
        item.dataset.state = "running";
      }
      try {
        await work();
        if (item) {
          item.dataset.state = "done";
        }
      } catch (failure) {
        if (item) {
          item.dataset.state = "failed";
          const reason = document.createElement("span");
          reason.className = "step-error";
          reason.textContent = String(failure);
          item.appendChild(reason);
        }
        throw failure;
      }
    };

    const url = siteUrlFor(name, tld, https.checked);
    try {
      await runStep("folder", () => invoke("quick_app", { kind: "blank", name }));
      if (tld !== settings.tld) {
        await runStep("tld", () => invoke("save_settings", { settings: { ...settings, tld } }));
      } else {
        const item = items.get("tld");
        if (item) {
          item.dataset.state = "skipped";
          item.textContent = `Save the TLD: already ${tld}`;
        }
      }
      if (https.checked) {
        await runStep("cert", () => invoke("make_cert", { name }));
      } else {
        const item = items.get("cert");
        if (item) {
          item.dataset.state = "skipped";
          item.textContent = "Create the HTTPS certificate: not requested";
        }
      }
      await runStep("sync", () => invoke("sync_sites"));
      lastSyncAt = new Date();
      await runStep("open", () => invoke("open_url", { url }));
      banner(`${name} is ready at ${url}`, "success");
      await refresh();
      finish();
    } catch (failure) {
      // Satu tempat saja: pesan di dalam dialog. Banner yang muncul bersamaan
      // membuat pengguna melihat kesalahan yang sama dua kali.
      error.textContent = `The site was not finished: ${String(failure)}`;
      error.classList.remove("hidden");
      ok.disabled = false;
      cancel.disabled = false;
      nameInput.disabled = false;
      tldInput.disabled = false;
      https.disabled = false;
      await refresh();
    }
  }

  cancel.textContent = "Cancel";
  form.addEventListener("submit", onSubmit);
  cancel.addEventListener("click", onCancel);
  dialog.addEventListener("cancel", onCancel);
  dialog.showModal();
}

/// Perangkap fokus untuk dialog: Tab dan Shift+Tab berputar di dalam dialog,
/// jadi fokus tidak pernah jatuh ke body saat tombol submit sedang nonaktif.
/// Peramban modern sudah melakukannya untuk showModal(); perangkap ini membuat
/// perilakunya sama di semua peramban dan bisa diuji.
const perangkapTerpasang = new WeakSet<HTMLDialogElement>();

function pasangPerangkapFokus(dialog: HTMLDialogElement): void {
  if (perangkapTerpasang.has(dialog)) {
    return;
  }
  perangkapTerpasang.add(dialog);
  dialog.addEventListener("keydown", (event) => {
    if (event.key !== "Tab") {
      return;
    }
    const daftar = [...dialog.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
    )].filter((node) => !node.hasAttribute("hidden") && !node.closest(".hidden"));
    if (daftar.length === 0) {
      event.preventDefault();
      return;
    }
    const pertama = daftar[0];
    const terakhir = daftar[daftar.length - 1];
    const aktif = document.activeElement as HTMLElement | null;
    if (event.shiftKey && (aktif === pertama || !dialog.contains(aktif))) {
      event.preventDefault();
      terakhir.focus();
    } else if (!event.shiftKey && (aktif === terakhir || !dialog.contains(aktif))) {
      event.preventDefault();
      pertama.focus();
    }
  });
}

// ---------------------------------------------------------------- dialog

type DialogField = {
  key: string;
  label: string;
  hint?: string;
  placeholder?: string;
  /** Nilai awal kolom. Dipakai supaya pengguna melihat nilai yang berlaku
   * sekarang, bukan kolom kosong yang menyembunyikan keadaan sebenarnya. */
  value?: string;
  /** Kolom rahasia: teksnya disamarkan dan tidak disimpan peramban. */
  secret?: boolean;
  validate: (raw: string) => string | null;
};

// Form dialog sederhana dengan validasi per kolom. Run adalah satu-satunya
// tombol submit (Enter menjalankan Run) dan nonaktif selama ada kolom yang
// belum valid; Cancel tombol biasa.
function askForm(
  title: string,
  fields: DialogField[],
  submitLabel = "Run",
): Promise<Record<string, string> | null> {
  const dialog = el<HTMLDialogElement>("dialog");
  const form = el<HTMLFormElement>("dialog-form");
  const body = el<HTMLDivElement>("dialog-body");
  const ok = el<HTMLButtonElement>("dialog-ok");
  const cancel = el<HTMLButtonElement>("dialog-cancel");

  // Dialog yang tertinggal terbuka tidak boleh membuat showModal() gagal.
  if (dialog.open) {
    dialog.close("cancel");
  }

  el("dialog-title").textContent = title;
  ok.textContent = submitLabel;
  pasangPerangkapFokus(dialog);
  body.innerHTML = "";
  const inputs = new Map<string, HTMLInputElement>();
  const errors = new Map<string, HTMLSpanElement>();

  fields.forEach((field, index) => {
    const wrap = document.createElement("label");
    wrap.appendChild(document.createTextNode(field.label));
    const input = document.createElement("input");
    // Token dan sandi tidak boleh terbaca di layar: kolom rahasia memakai
    // type=password, dan peramban tidak diminta mengingatnya.
    input.type = field.secret ? "password" : "text";
    input.name = field.key;
    input.spellcheck = false;
    input.autocomplete = field.secret ? "new-password" : "off";
    if (field.placeholder) {
      input.placeholder = field.placeholder;
    }
    if (field.value !== undefined) {
      input.value = field.value;
    }
    if (index === 0) {
      input.autofocus = true;
      input.required = true;
    }
    wrap.appendChild(input);
    if (field.hint) {
      const hint = document.createElement("span");
      hint.className = "panel-note";
      hint.textContent = field.hint;
      wrap.appendChild(hint);
    }
    const error = document.createElement("span");
    error.className = "field-error";
    error.setAttribute("role", "alert");
    wrap.appendChild(error);
    body.appendChild(wrap);
    inputs.set(field.key, input);
    errors.set(field.key, error);
  });

  return new Promise<Record<string, string> | null>((resolve) => {
    let settled = false;
    // Pesan galat baru muncul setelah kolom disentuh atau setelah percobaan
    // submit, supaya dialog tidak dibuka dengan tulisan merah.
    let touched = false;
    const finish = (value: Record<string, string> | null): void => {
      if (settled) {
        return;
      }
      settled = true;
      form.removeEventListener("submit", onSubmit);
      cancel.removeEventListener("click", onCancel);
      dialog.removeEventListener("cancel", onCancel);
      if (dialog.open) {
        dialog.close(value === null ? "cancel" : "ok");
      }
      resolve(value);
    };
    // Dialog dengan lebih dari satu kolom (Quick App yang mengunduh arsip)
    // mematikan Run sampai semua kolom valid. Dialog satu kolom tetap membiarkan
    // Run aktif dan menolak lewat validasi submit, supaya Enter selalu bekerja.
    const disableUntilValid = fields.length > 1;
    const validate = (): boolean => {
      let valid = true;
      for (const field of fields) {
        const input = inputs.get(field.key);
        const message = field.validate(input?.value ?? "");
        const error = errors.get(field.key);
        if (error) {
          error.textContent = touched ? (message ?? "") : "";
        }
        if (input) {
          if (message === null) {
            input.removeAttribute("aria-invalid");
          } else {
            input.setAttribute("aria-invalid", "true");
          }
        }
        if (message !== null) {
          valid = false;
        }
      }
      ok.disabled = disableUntilValid ? !valid : false;
      return valid;
    };
    const collect = (): Record<string, string> => {
      const values: Record<string, string> = {};
      for (const field of fields) {
        values[field.key] = (inputs.get(field.key)?.value ?? "").trim();
      }
      return values;
    };
    const onInput = (): void => {
      touched = true;
      validate();
    };
    const onSubmit = (event: SubmitEvent): void => {
      event.preventDefault();
      touched = true;
      if (!validate()) {
        inputs.get(fields[0].key)?.focus();
        return;
      }
      finish(collect());
    };
    const onCancel = (): void => {
      finish(null);
    };
    for (const input of inputs.values()) {
      input.addEventListener("input", onInput);
      // Enter divalidasi di sini juga: nilai yang diisi lewat skrip tidak
      // memicu kejadian input, dan Enter harus tetap menjalankan Run.
      input.addEventListener("keydown", (event) => {
        if (event.key !== "Enter") {
          return;
        }
        event.preventDefault();
        touched = true;
        if (validate()) {
          finish(collect());
        } else {
          inputs.get(fields[0].key)?.focus();
        }
      });
    }
    form.addEventListener("submit", onSubmit);
    cancel.addEventListener("click", onCancel);
    // Escape membatalkan lewat kejadian cancel. Kejadian close tidak dipakai:
    // dialog yang ditutup paksa tidak boleh membatalkan permintaan yang baru.
    dialog.addEventListener("cancel", onCancel);
    validate();
    dialog.showModal();
    inputs.get(fields[0].key)?.focus();
  });
}

function projectNameError(raw: string): string | null {
  const text = raw.trim();
  if (text === "") {
    return "Enter a project name.";
  }
  if (text.length > 40) {
    return "Use at most 40 characters.";
  }
  if (!/^[a-z0-9][a-z0-9-]*$/.test(text)) {
    return "Use lowercase letters, digits and hyphens, starting with a letter or digit.";
  }
  if (text.endsWith("-")) {
    return "Do not end with a hyphen.";
  }
  return null;
}

// Quick App hanya menawarkan proyek kosong dan Laravel. Laravel diunduh lewat
// Composer, jadi dialog cukup meminta nama proyek.
async function openQuickApp(kind: string, title: string): Promise<void> {
  const values = await askForm(title, [
    {
      key: "name",
      label: "Project name (lowercase letters, digits, hyphens)",
      hint: "The folder is created in www with this name.",
      validate: projectNameError,
    },
  ]);
  if (values === null) {
    return;
  }
  // Perintah ini bisa lama (Laravel memakai Composer), jadi keadaannya
  // ditulis di banner sebelum perintah dijalankan: pengguna harus bisa melihat
  // bahwa Larasan masih bekerja, bukan diam tanpa penanda. Ringkasan akhirnya
  // memakai apa yang dilaporkan backend: folder hasil dan catatannya.
  // Selama perintah berjalan, banner menyebut sudah berapa detik. Laravel
  // diunduh lewat Composer, jadi tanpa angka ini pengguna tidak bisa
  // membedakan "masih mengunduh" dari "macet". Angka ini hanya waktu berjalan,
  // bukan daftar langkah yang tidak dilaporkan backend.
  const awal = Date.now();
  const tulisBerjalan = (): void => {
    const detik = Math.floor((Date.now() - awal) / 1000);
    banner(
      kind === "laravel"
        ? `Working... creating ${values.name} (${detik} s). Laravel is downloaded through Composer, so this needs an internet connection.`
        : `Working... creating ${values.name} (${detik} s).`,
      "info",
    );
  };
  tulisBerjalan();
  const jamBerjalan = window.setInterval(tulisBerjalan, 1000);
  try {
    const plan = await call<{ name: string; dir: string; notes?: string[] }>("quick_app", {
      kind,
      name: values.name,
    });
    const catatan = (plan.notes ?? []).filter((item) => item.trim() !== "");
    banner(
      [`Project ${plan.name} created at ${plan.dir}.`, ...catatan].join(" "),
      "success",
      plan.dir,
    );
  } catch (error) {
    // Satu banner yang memuat alasannya. Sebelumnya kalimat di sini menimpa
    // banner galat dari call() dan menunjuk pesan yang sudah terhapus.
    banner(
      `The project ${values.name} was not created: ${String(error)}`,
      "error",
    );
  } finally {
    window.clearInterval(jamBerjalan);
  }
  await refresh();
}

// ---------------------------------------------------------------- menu

function buildMenu(nodes: MenuNode[], nested = false): HTMLElement {
  const box = document.createElement("div");
  if (nested) {
    box.className = "submenu";
    box.setAttribute("role", "menu");
  }
  for (const node of nodes) {
    if (node.separator) {
      const line = document.createElement("div");
      line.className = "menu-sep";
      line.setAttribute("role", "separator");
      box.appendChild(line);
      continue;
    }
    const item = document.createElement("div");
    item.className = "menu-item";
    item.setAttribute("role", "menuitem");
    item.tabIndex = -1;

    const check = document.createElement("span");
    check.className = "check";
    check.textContent = node.check ? "✓" : "";
    item.appendChild(check);

    if (node.icon) {
      const ico = document.createElement("span");
      ico.className = "mico";
      ico.innerHTML = ICONS[node.icon] ?? "";
      item.appendChild(ico);
    }

    const label = document.createElement("span");
    label.className = "label";
    label.textContent = node.label;
    item.appendChild(label);

    if (node.submenu) {
      const arrow = document.createElement("span");
      arrow.className = "arrow";
      arrow.textContent = "›";
      item.appendChild(arrow);
      item.setAttribute("aria-haspopup", "menu");
      item.setAttribute("aria-expanded", "false");
      item.appendChild(buildMenu(node.submenu, true));
      item.addEventListener("mouseenter", () => {
        item.classList.add("open");
        item.setAttribute("aria-expanded", "true");
        fitSubmenu(item);
      });
      item.addEventListener("mouseleave", () => {
        item.classList.remove("open");
        item.setAttribute("aria-expanded", "false");
      });
      // Fokus saja tidak membuka submenu; kalau sudah dibuka lewat papan tik,
      // posisinya dihitung ulang saat fokus berpindah.
      item.addEventListener("focus", () => {
        if (item.classList.contains("open")) {
          fitSubmenu(item);
        }
      });
    } else if (node.action) {
      const action = node.action;
      item.addEventListener("click", () => {
        hideMenu();
        action();
      });
    } else {
      item.setAttribute("aria-disabled", "true");
    }
    box.appendChild(item);
  }
  return box;
}

function childItems(node: HTMLElement): HTMLElement[] {
  const parent = node.parentElement;
  if (!parent) {
    return [];
  }
  return Array.from(parent.children).filter(
    (child): child is HTMLElement => child instanceof HTMLElement && child.classList.contains("menu-item"),
  );
}

// Submenu memakai posisi fixed dan ditempatkan dari ukuran item induk, jadi
// tidak terpotong oleh menu yang bisa menggulir, dan bisa dibalik ke kiri bila
// tidak muat di tepi kanan jendela.
function fitSubmenu(item: HTMLElement): void {
  const sub = item.querySelector(":scope > .submenu");
  if (!(sub instanceof HTMLElement)) {
    return;
  }
  sub.style.maxHeight = `${Math.max(120, window.innerHeight - 16)}px`;
  sub.classList.add("measure");
  const measured = sub.getBoundingClientRect();
  sub.classList.remove("measure");
  const itemRect = item.getBoundingClientRect();

  let left = itemRect.right - 2;
  const flipped = left + measured.width > window.innerWidth - 8;
  if (flipped) {
    left = itemRect.left - measured.width + 2;
  }
  if (left < 8) {
    left = 8;
  }
  let top = itemRect.top - 5;
  if (top + measured.height > window.innerHeight - 8) {
    top = window.innerHeight - 8 - measured.height;
  }
  if (top < 8) {
    top = 8;
  }
  sub.classList.toggle("flip", flipped);
  sub.style.left = `${Math.round(left)}px`;
  sub.style.top = `${Math.round(top)}px`;
}

function placeMenu(x: number, y: number): void {
  const menu = el<HTMLDivElement>("menu");
  menu.classList.remove("hidden");
  menu.style.maxHeight = `${Math.max(120, window.innerHeight - 16)}px`;
  menu.style.left = "0px";
  menu.style.top = "0px";
  // Dua putaran ukur: tinggi menu bisa berubah setelah lebarnya ditetapkan.
  for (let pass = 0; pass < 2; pass += 1) {
    const rect = menu.getBoundingClientRect();
    let left = x;
    let top = y;
    if (left + rect.width > window.innerWidth - 8) {
      left = window.innerWidth - rect.width - 8;
    }
    if (top + rect.height > window.innerHeight - 8) {
      top = window.innerHeight - rect.height - 8;
    }
    menu.style.left = `${Math.max(8, Math.round(left))}px`;
    menu.style.top = `${Math.max(8, Math.round(top))}px`;
  }
}

function focusFirstItem(): void {
  const menu = el<HTMLDivElement>("menu");
  const first = Array.from(menu.children).find(
    (child): child is HTMLElement => child instanceof HTMLElement && child.classList.contains("menu-item"),
  );
  if (first) {
    first.focus();
  }
}

/// Kontrol yang bisa difokus, dalam urutan dokumen, sama seperti Tab peramban.
function kontrolBisaDifokus(): HTMLElement[] {
  const pemilih =
    'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
  return [...document.querySelectorAll<HTMLElement>(pemilih)].filter((node) => {
    if (node.hasAttribute("hidden") || node.closest(".hidden")) {
      return false;
    }
    const kotak = node.getBoundingClientRect();
    return kotak.width > 0 || kotak.height > 0 || node === document.activeElement;
  });
}

/// Memindahkan fokus sejumlah langkah dari sebuah kontrol, dengan pembungkusan.
function geserFokus(dari: HTMLElement, langkah: number): void {
  const daftar = kontrolBisaDifokus();
  const posisi = daftar.indexOf(dari);
  if (posisi < 0 || daftar.length === 0) {
    return;
  }
  const tujuan = (posisi + langkah + daftar.length) % daftar.length;
  daftar[tujuan].focus();
}

function openMenuAt(x: number, y: number): void {
  const menu = el<HTMLDivElement>("menu");
  menu.innerHTML = "";
  // buildMenu mengembalikan wadah; isinya dipindah ke #menu supaya item menu
  // menjadi anak langsung #menu (dipakai untuk fokus dan navigasi panah).
  const built = buildMenu(menuNodes());
  while (built.firstChild) {
    menu.appendChild(built.firstChild);
  }
  placeMenu(x, y);
  el("menu-button").setAttribute("aria-expanded", "true");
  focusFirstItem();
}

function showMenu(): void {
  const button = el("menu-button").getBoundingClientRect();
  openMenuAt(button.left + 8, button.bottom + 2);
}

function hideMenu(): void {
  el("menu").classList.add("hidden");
  el("menu-button").setAttribute("aria-expanded", "false");
}

function menuVisible(): boolean {
  return !el("menu").classList.contains("hidden");
}

function handleMenuKey(event: KeyboardEvent): void {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement) || !active.classList.contains("menu-item")) {
    return;
  }
  const submenu = active.querySelector(":scope > .submenu");
  switch (event.key) {
    case "ArrowDown":
    case "ArrowUp": {
      event.preventDefault();
      const items = childItems(active);
      const index = items.indexOf(active);
      const step = event.key === "ArrowDown" ? 1 : -1;
      const next = items[(index + step + items.length) % items.length];
      if (next) {
        next.focus();
      }
      break;
    }
    case "Home":
    case "End": {
      event.preventDefault();
      const items = childItems(active);
      const next = event.key === "Home" ? items[0] : items[items.length - 1];
      if (next) {
        next.focus();
      }
      break;
    }
    case "ArrowRight": {
      if (submenu instanceof HTMLElement) {
        event.preventDefault();
        active.classList.add("open");
        active.setAttribute("aria-expanded", "true");
        fitSubmenu(active);
        const first = childItems(submenu)[0] ?? (submenu.querySelector(".menu-item") as HTMLElement | null);
        if (first) {
          first.focus();
        }
      }
      break;
    }
    case "ArrowLeft": {
      const box = active.parentElement;
      if (box && box.classList.contains("submenu")) {
        event.preventDefault();
        const owner = box.parentElement;
        if (owner instanceof HTMLElement) {
          owner.classList.remove("open");
          owner.setAttribute("aria-expanded", "false");
          owner.focus();
        }
      }
      break;
    }
    case "Escape": {
      event.preventDefault();
      const box = active.parentElement;
      if (box && box.classList.contains("submenu")) {
        const owner = box.parentElement;
        if (owner instanceof HTMLElement) {
          owner.classList.remove("open");
          owner.setAttribute("aria-expanded", "false");
          owner.focus();
          break;
        }
      }
      hideMenu();
      el("menu-button").focus();
      break;
    }
    case "Tab": {
      // Menu terbuka tidak boleh membiarkan Tab membuang fokus ke body atau ke
      // tombol jendela di bawah menu: menu ditutup lebih dulu, fokus kembali ke
      // tombol Menu, lalu dipindahkan ke kontrol sesudahnya (atau sebelumnya
      // dengan Shift+Tab). Tidak ada keadaan menu tergambar tanpa fokus di
      // dalamnya.
      event.preventDefault();
      hideMenu();
      const pembuka = el("menu-button");
      pembuka.focus();
      geserFokus(pembuka, event.shiftKey ? -1 : 1);
      break;
    }
    case "Enter":
    case " ": {
      event.preventDefault();
      if (submenu instanceof HTMLElement) {
        active.classList.toggle("open");
        active.setAttribute("aria-expanded", active.classList.contains("open") ? "true" : "false");
        fitSubmenu(active);
      } else {
        active.click();
      }
      break;
    }
    default:
      break;
  }
}

// Versi PHP dengan port FastCGI-nya. Port adalah milik VERSI, bukan milik versi
// yang sedang aktif, jadi pengguna perlu melihatnya di sebelah versi supaya
// vhost yang menunjuk 9001 tidak terasa seperti kesalahan.
function portLabel(component: { ports?: Record<string, number> | null } | undefined, version: string): string {
  const port = component?.ports?.[version];
  return port ? `${version} · port ${port}` : version;
}

function versionSubmenu(componentId: string): MenuNode[] {
  const component = snapshot?.components.find((item) => item.id === componentId);
  if (!component || component.installed.length === 0) {
    return [{ label: "No version installed" }];
  }
  return component.installed.map((version) => ({
    label: portLabel(component, version),
    check: version === component.active,
    action: async () => {
      await call("switch_version", { id: componentId, version });
      banner(`${componentId} switched to version ${version}`, "success");
      await refresh();
    },
  }));
}

function serviceMenu(serviceId: string): MenuNode[] {
  const service = snapshot?.services.find((item) => item.id === serviceId);
  const running = service?.running ?? false;
  const display = service?.display ?? serviceId;
  const nodes: MenuNode[] = [
    {
      label: running ? `Stop ${display}` : `Start ${display}`,
      icon: running ? "m_stop" : "m_start",
      action: async () => {
        if (running) {
          await call("stop_service", { id: serviceId, urutan: urutanLayanan() });
        } else {
          await call("start_service", { id: serviceId, urutan: urutanLayanan() });
        }
        await refresh();
      },
    },
  ];
  if (running) {
    nodes.push({
      label: `Restart ${display}`,
      icon: "m_restart",
      action: async () => {
        await call("restart_service", { id: serviceId, urutan: urutanLayanan() });
        banner(`${display} restarted.`, "success");
        await refresh();
      },
    });
  }
  nodes.push({ label: "Log", action: () => void openLog(serviceId) });
  return nodes;
}

// Menu Stop/Start menjalankan perintah yang sama dengan tautan di kepala
// bagian Services, jadi hasilnya harus terlihat sama: banner dengan kata kerja
// yang sesuai aksi dan daftar kegagalan apa adanya. Dulu jalur ini hanya
// memanggil perintah lalu refresh, sehingga layanan yang gagal berhenti tidak
// pernah diberitahukan kepada pengguna.
async function jalankanSemuaLayanan(berhenti: boolean): Promise<void> {
  const kerja = kabarKerja(berhenti ? "Working... stopping all services" : "Working... starting all services");
  try {
    const report = await call<ActionReport>(berhenti ? "stop_all" : "start_all", { urutan: urutanLayanan() });
    selesaiKerja(kerja);
    banner(
      reportText(report, berhenti ? "stopped" : "started") ||
        (berhenti ? "All services stopped" : "All services were asked to start"),
      report.failed.length ? "error" : "success",
    );
  } catch {
    // call() sudah menampilkan galatnya di banner.
  }
  selesaiKerja(kerja);
  await refresh();
}

function menuNodes(): MenuNode[] {
  const sites = snapshot?.sites ?? [];
  const webServer = snapshot?.settings.web_server === "nginx" ? "nginx" : "apache";
  const webLabel = webServer === "nginx" ? "Nginx" : "Apache";
  const anyRunning = (snapshot?.services ?? []).some((service) => service.running);

  return [
    {
      label: "Larasan",
      icon: "m_app",
      submenu: [
        { label: "About Larasan", action: openAbout },
        { label: "Help", action: openHelp },
      ],
    },
    {
      label: "www",
      icon: "m_www",
      submenu: [
        ...sites.map<MenuNode>((site) => ({
          label: site.paused ? `${site.name} (paused)` : site.name,
          action: () => void call("open_url", { url: site.url }),
        })),
        { separator: true, label: "" },
        { label: "Sites...", action: openSites },
        { label: "Open the www folder", action: () => void call("open_path", { kind: "www" }) },
      ],
    },
    {
      label: "Quick app",
      icon: "m_quick",
      submenu: [
        { label: "Blank project", action: () => void openQuickApp("blank", "Blank project") },
        { label: "Laravel", action: () => void openQuickApp("laravel", "Laravel") },
      ],
    },
    {
      label: "Tools",
      icon: "m_tools",
      submenu: [
        { label: "Components...", action: openComponents },
        {
          label: "Profiles",
          submenu: [
            ...profileMenu(),
            { separator: true, label: "" },
            { label: "Profile details...", action: openProfiles },
          ],
        },
        { label: "Log", action: () => void openLog() },
        { label: "Database...", action: openDatabase },
        { label: "Terminal", action: () => void call("open_path", { kind: "terminal" }) },
        { label: "Root folder", action: () => void call("open_path", { kind: "root" }) },
        { label: "Set up components...", icon: "m_tools", action: openSetup },
        { label: "Preferences...", icon: "m_prefs", action: openSettings },
        // Reset satu tindakan: pengguna yang memperbesar tampilan sampai tidak
        // bisa dipakai harus selalu punya jalan kembali ke 100 persen.
        { label: "Reset zoom to 100%", action: () => terapkanZoom(1) },
        { label: "Help", icon: "m_help", action: openHelp },
      ],
    },
    { separator: true, label: "" },
    {
      label: webLabel,
      icon: "m_server",
      check: (snapshot?.services ?? []).some((service) => service.id === webServer && service.running),
      submenu: serviceMenu(webServer),
    },
    {
      label: "MySQL",
      icon: "m_db",
      check: (snapshot?.services ?? []).some((service) => service.id === "mysql" && service.running),
      submenu: [
        ...serviceMenu("mysql"),
        {
          label: "Backup database",
          action: () =>
            void openPanel("Backup database", (body) => {
              const note = document.createElement("p");
              note.className = "panel-note";
              note.textContent = "Enter a database name and run the backup. Files are written to data/backups.";
              const input = document.createElement("input");
              input.placeholder = "database name";
              input.setAttribute("aria-label", "Database name");
              const row = panelActions(body);
              const run = actionButton("Back up now", () => {
                void (async () => {
                  const name = input.value.trim();
                  if (name === "") {
                    banner("Enter a database name first.", "error");
                    return;
                  }
                  run.disabled = true;
                  try {
                    const path = await call<string>("backup_now", { engine: "mysql", database: name });
                    banner(`Backup written: ${path}`, "success");
                  } catch {
                    // call() sudah menampilkan galatnya di banner.
                  } finally {
                    run.disabled = false;
                  }
                })();
              });
              row.append(input, run);
              body.prepend(note);
            }),
        },
        { label: "dir: data", action: () => void call("open_path", { kind: "data" }) },
      ],
    },
    {
      label: "PHP",
      icon: "m_code",
      submenu: [
        { label: "Version", submenu: versionSubmenu("php") },
        { label: "Extensions", action: () => void openExtensions() },
        { label: "php.ini", action: () => void openPhpIni() },
        { label: "dir: etc", action: () => void call("open_path", { kind: "etc" }) },
      ],
    },
    { separator: true, label: "" },
    anyRunning
      ? { label: "Stop", icon: "m_stop", action: () => void jalankanSemuaLayanan(true) }
      : { label: "Start", icon: "m_start", action: () => void jalankanSemuaLayanan(false) },
    { separator: true, label: "" },
    { label: "Preferences...", icon: "m_prefs", action: openSettings },
    { separator: true, label: "" },
    // Aplikasi Windows tanpa Quit di menunya terasa janggal: pengguna mencari
    // jalan keluar di menu, bukan hanya di tombol tutup jendela. Aksinya sama
    // dengan tombol itu, perintah yang sudah ada.
    {
      label: "Quit Larasan",
      icon: "m_quit",
      action: () => void invoke("window_action", { action: "close" }),
    },
  ];
}

// ---------------------------------------------------------------- panels lain

function openSites(): void {
  openPanel("Sites", (body) => {
    const sites = snapshot?.sites ?? [];
    if (sites.length === 0) {
      const note = document.createElement("p");
      note.className = "panel-note";
      note.textContent = "There are no folders in www yet. Create a project from the Quick app menu.";
      body.appendChild(note);
      return;
    }
    const list = document.createElement("div");
    list.className = "setup-list";
    for (const site of sites) {
      const row = document.createElement("div");
      row.className = "setup-row";
      const name = document.createElement("span");
      name.className = "setup-name";
      name.textContent = site.name;
      const state = document.createElement("span");
      state.className = "setup-state";
      state.textContent = site.paused ? "paused" : site.url;
      const actions = document.createElement("span");
      actions.className = "setup-actions";
      actions.appendChild(actionButton("Open", () => void call("open_url", { url: site.url })));
      actions.appendChild(
        actionButton(site.paused ? "Resume" : "Pause", () => {
          void (async () => {
            const change = `${site.name} ${site.paused ? "resumed" : "paused"}. `;
            try {
              const report = await call<SyncReport>("set_site_paused", {
                name: site.name,
                paused: !site.paused,
              });
              if (report && typeof report.files_written === "number") {
                showSyncReport(report, change);
              } else {
                banner(change.trim(), "success");
              }
            } catch {
              // Galat dari engine ditampilkan apa adanya oleh call().
            }
            await refresh();
            openSites();
          })();
        }),
      );
      actions.appendChild(actionButton("Open www folder", () => void call("open_path", { kind: "www" })));
      if (!site.tls) {
        // SSL satu klik: mkcert membuat sertifikat untuk situs ini, lalu sync
        // menulis vhost HTTPS-nya. Kalau mkcert belum terpasang, engine
        // menolak dengan pesan yang menyebut komponennya.
        actions.appendChild(
          actionButton("Enable HTTPS", () => {
            void (async () => {
              try {
                await call("make_cert", { name: site.name });
                // Vhost HTTPS baru ada setelah sync. Laporan sync dipakai apa
                // adanya supaya restart atau web server yang berhenti ikut
                // terlihat, bukan disembunyikan di balik pesan sukses.
                const report = await call<SyncReport>("sync_sites");
                showSyncReport(report, `HTTPS enabled for ${site.name}. `);
              } catch {
                // call() sudah menampilkan galatnya apa adanya.
                return;
              }
              await refresh();
              if (panelIs("Sites")) {
                openSites();
              }
            })();
          }),
        );
      }
      row.append(name, state, actions);
      list.appendChild(row);
    }
    body.appendChild(list);

    // Tombol sync selalu ada: setelah sync pertama pun pengguna harus bisa
    // menulis vhost untuk folder yang baru ditambahkan tanpa menjalankan ulang
    // aplikasi.
    const note = document.createElement("p");
    note.className = "panel-note";
    // Yang membuat sebuah folder terlewat adalah namanya, bukan isinya:
    // vhost::discover_sites memakai validate_name, dan folder yang namanya
    // bukan huruf kecil/angka/tanda hubung (atau yang dimulai dengan titik
    // atau garis bawah) dilewati. Folder tanpa index file tetap menjadi situs.
    if (lastSkippedFolders === null) {
      note.textContent =
        "Larasan writes one vhost per folder in www. A folder is skipped when its name is not a site name (lowercase letters, digits and hyphens); run Sync sites to see which ones.";
    } else if (lastSkippedFolders.length > 0) {
      note.textContent = `Skipped in the last sync: ${lastSkippedFolders.join(", ")}. A folder is skipped when its name is not a site name (lowercase letters, digits and hyphens) or when it starts with a dot or an underscore.`;
    } else {
      note.textContent = "Every folder in www was written on the last sync.";
    }
    const row = document.createElement("div");
    row.className = "panel-actions";
    const run = document.createElement("button");
    run.className = "link-btn panel-btn";
    run.textContent = "Sync sites now";
    run.addEventListener("click", () => {
      void (async () => {
        run.disabled = true;
        try {
          await runSyncSites();
        } finally {
          run.disabled = false;
        }
        openSites();
      })();
    });
    row.appendChild(run);
    body.append(note, row);
  });
}

// ---------------------------------------------------------------- database

function engineLabel(engine: string): string {
  // Nama mesin yang dikenal selalu punya bentuk tertulis. Yang tidak dikenal
  // tidak pernah dikembalikan mentah: "postgres" huruf kecil di daftar
  // pemulihan terbaca seperti kesalahan, dan mesin baru dari backend tidak
  // boleh muncul sebagai potongan kode di layar pengguna.
  if (engine === "mysql") {
    return "MariaDB";
  }
  if (engine === "postgres") {
    return "PostgreSQL";
  }
  const bersih = engine.trim();
  if (bersih === "") {
    return "Unknown engine";
  }
  return `Unknown engine (${bersih})`;
}

// Waktu dibuat dari manifest backup (detik Unix). Nilai yang tidak masuk akal
// ditampilkan sebagai "unknown time", bukan tanggal 1970.
function backupTime(createdAt: number): string {
  if (!Number.isFinite(createdAt) || createdAt <= 0) {
    return "unknown time";
  }
  return new Date(createdAt * 1000).toLocaleString();
}

function fileName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

// Panel Database: keadaan service dan database bawaan, lalu Restore. Daftar
// backup dibaca dari manifest lewat perintah `list_backups`; kalau perintah
// itu tidak ada, panel mengatakannya dan tidak menawarkan kolom berkas yang
// harus diketik sendiri.
// Satu tombol "Open in SQLsan" untuk panel Database dan halaman situs.
// Pesan galat backend (belum terpasang, versi terlalu lama) dibiarkan apa
// adanya di banner, tidak diganti dengan kalimat sendiri.
function sqlsanAction(
  access: DatabaseAccess | undefined,
  running: boolean,
  engine: "mysql" | "postgres" = "mysql",
): HTMLButtonElement {
  const button = document.createElement("button");
  button.className = "link-btn panel-btn";
  // Label menyebut mesinnya. Dua baris database di panel yang sama memanggil
  // aksi ini, dan dua tombol berlabel sama persis tidak bisa dibedakan.
  button.textContent = `Open in SQLsan (${engine === "postgres" ? "PostgreSQL" : "MariaDB"})`;
  if (!access) {
    button.disabled = true;
    button.title = "Larasan has no database yet. Start MariaDB once.";
    return button;
  }
  if (!running) {
    // Nama layanannya disebut dari aksesnya sendiri: kalimat "Start MariaDB"
    // pada tombol PostgreSQL membuat pengguna mencari layanan yang salah.
    const nama = access.engine === "postgres" ? "PostgreSQL" : "MariaDB";
    button.disabled = true;
    button.title = `Start ${nama} first: SQLsan connects to a running server.`;
    return button;
  }
  button.title = `Open SQLsan connected to ${access.database} at 127.0.0.1:${access.port}`;
  button.addEventListener("click", () => {
    void (async () => {
      button.disabled = true;
      try {
        await call("open_sqlsan", {
          host: "127.0.0.1",
          port: access.port,
          user: access.user,
          database: access.database,
        });
      } catch {
        // call() sudah menampilkan pesan backend apa adanya.
      } finally {
        button.disabled = false;
      }
    })();
  });
  return button;
}

function openDatabase(): void {
  // MariaDB selalu ada; PostgreSQL hanya kalau terpasang.
  const rows = (snapshot?.services ?? []).filter(
    (service) => service.id === "mysql" || service.id === "postgres",
  );
  const databases = snapshot?.databases ?? [];
  openPanel("Database", (body) => {
    // Satu blok per mesin: keterangan database dan tombol SQLsan-nya duduk di
    // blok yang sama. Sebelumnya kedua keterangan menumpuk di satu blok dan
    // kedua tombolnya di blok lain sesudahnya, sehingga tombol PostgreSQL
    // terpisah dari database yang dibukanya oleh keterangan MariaDB.
    // Keadaan tombol MariaDB mengikuti layanan database mana pun yang menyala;
    // itu perilaku yang sudah ada dan tidak diubah di sini.
    const mariaJalan = rows.some((service) => service.running);
    for (const id of ["mysql", "postgres"] as const) {
      const service = rows.find((item) => item.id === id);
      if (!service) {
        continue;
      }
      // Akses database diambil dari yang dilaporkan engine, bukan diketik ulang
      // oleh pengguna.
      const access = databases.find((item) => item.engine === id);
      const blok = document.createElement("section");
      blok.className = "db-block";
      // Mesinnya ditulis di atribut juga, bukan hanya di teks: uji dan pembaca
      // layar bisa menunjuk blok ini tanpa menebak dari urutannya.
      blok.dataset.engine = id;

      const keadaan = `${service.display}: ${service.running ? "running" : "stopped"}, port ${service.ports.join("/")}`;
      const keterangan = document.createElement("pre");
      keterangan.textContent = access
        ? `${keadaan}\n  database ${access.database}, user ${access.user} at ${access.host}:${access.port}${
            access.ready
              ? ""
              : " (default database not created yet: start the service once)"
          }\n  password file: ${access.password_path}`
        : keadaan;
      blok.appendChild(keterangan);

      const aksi = document.createElement("div");
      aksi.className = "panel-actions full";
      const catatan = document.createElement("span");
      catatan.className = "panel-note";
      if (id === "mysql") {
        // Database bawaan baru dibuat saat MariaDB pertama kali dinyalakan.
        // Selama itu `access` sudah ada tetapi `ready` masih false: membuka
        // SQLsan ke database yang belum ada, atau menawarkan backup database
        // yang belum ada, hanya menghasilkan galat. Kalimatnya menyebut
        // keadaan yang sebenarnya.
        catatan.textContent = access
          ? access.ready
            ? "SQLsan opens connected to this database. It asks for the password itself."
            : "The default database is created the first time MariaDB starts."
          : "Start MariaDB once so Larasan creates its database.";
        aksi.append(sqlsanAction(access, mariaJalan, "mysql"), catatan);
      } else {
        // PostgreSQL: database contoh dan penggunanya dibuat Larasan sendiri,
        // dan tombol SQLsan-nya memakai koneksi yang dilaporkan engine - bukan
        // angka yang diketik ulang di sini.
        catatan.textContent = access?.ready
          ? "SQLsan opens connected to the PostgreSQL sample database. It asks for the password itself."
          : "The PostgreSQL sample database and user are created the first time it starts, or with the button here.";
        const pgJalan = rows.some((item) => item.id === "postgres" && item.running);
        aksi.append(sqlsanAction(access, pgJalan, "postgres"), catatan);
        if (access && !access.ready) {
          const buat = document.createElement("button");
          buat.className = "link-btn panel-btn";
          buat.textContent = "Create sample database";
          buat.title = "Create the larasan database and user in PostgreSQL";
          buat.addEventListener("click", () => {
            void (async () => {
              buat.disabled = true;
              try {
                const pesan = await call<string>("create_postgres_database");
                banner(pesan, "success");
                await refresh();
                openDatabase();
              } catch {
                // call() sudah menampilkan galatnya apa adanya di banner.
                buat.disabled = false;
              }
            })();
          });
          aksi.appendChild(buat);
        }
      }
      blok.appendChild(aksi);
      body.appendChild(blok);
    }

    // Bagian backup dan pemulihan di bawah memakai akses yang sama dengan blok
    // di atas.
    const access = databases.find((item) => item.engine === "mysql");
    const pgAccess = databases.find((item) => item.engine === "postgres");
    // Keadaan backup otomatis: keberhasilan terakhir dan kegagalan terakhir
    // sama-sama disebut, supaya percobaan yang gagal tidak tersembunyi di
    // balik keberhasilan lama.
    const backupOtomatis = document.createElement("p");
    backupOtomatis.className = "panel-note backup-otomatis";
    const jamInterval = Number(snapshot?.settings.backup_interval_hours ?? 0);
    // Jadwal berlaku untuk kedua mesin. Menyebut satu jadwal tanpa menyebut
    // mesinnya membuat pemakai PostgreSQL tidak tahu apakah databasenya ikut
    // dijadwalkan atau tidak.
    const petaTerakhir = snapshot?.backup_terakhir_per_mesin ?? {};
    const petaGagal = snapshot?.backup_gagal_per_mesin ?? {};
    const labelMesin = (mesin: string) => mesin === "postgres" ? "PostgreSQL" : "MariaDB";
    const keadaanMesin = ["mysql", "postgres"].map((mesin) => {
      const gagal = petaGagal[mesin];
      const terakhir = petaTerakhir[mesin];
      return gagal
        ? `${labelMesin(mesin)}: the last automatic backup failed: ${gagal}`
        : terakhir === undefined
          ? `${labelMesin(mesin)}: no automatic backup has run yet.`
          : `${labelMesin(mesin)}: the last automatic backup was ${new Date(terakhir * 1000).toLocaleString()}.`;
    });
    const jadwal = jamInterval === 0
      ? "Automatic backups are off."
      : `Automatic backups run every ${jamInterval} hour${jamInterval === 1 ? "" : "s"} for both MariaDB and PostgreSQL.`;
    backupOtomatis.textContent = jadwal;
    body.appendChild(backupOtomatis);
    // Satu baris per mesin: kalimat yang menyatu sulit dipindai. Barisnya tetap
    // ada walau mesin itu belum pernah jalan atau gagal - justru itu yang
    // perlu terlihat.
    for (const baris of keadaanMesin) {
      const mesin = document.createElement("p");
      mesin.className = "panel-note backup-otomatis-mesin";
      mesin.textContent = baris;
      body.appendChild(mesin);
    }

    const backupHeading = document.createElement("h3");
    backupHeading.className = "help-heading";
    backupHeading.textContent = "Make a backup";
    const backupStatus = document.createElement("p");
    backupStatus.className = "panel-note";
    // Selama database bawaan belum dibuat, tidak ada yang bisa di-dump.
    // Menulis "Writes a .sql dump of ..." di keadaan itu menjanjikan berkas
    // yang tidak akan pernah dibuat.
    // Rotasi tidak bisa dimatikan: pengaturan dan backend sama-sama menolak
    // "keep 0 backup", dan prune() menyimpan paling sedikit satu. Jadi yang
    // ditulis adalah angka yang benar-benar dipakai, bukan tawaran mematikan
    // yang tidak ada.
    const simpanBerapa = Math.max(1, Number(snapshot?.settings.backup_keep ?? 1));
    const rotasi = `Larasan keeps the newest ${simpanBerapa} backup${simpanBerapa === 1 ? "" : "s"} and deletes older ones only if Larasan made them.`;
    backupStatus.textContent = access
      ? access.ready
        ? `Backs up ${access.database} to data/backups as a .sql file. ${rotasi}`
        : "The default database has not been created yet. Start MariaDB once, then come back to make a backup."
      : "Larasan has not created its database yet, so there is nothing to back up.";
    // Judul kecil per mesin: dua blok backup berdampingan tanpa pemisah
    // terbaca sebagai satu blok, dan pembaca tidak tahu kalimat mana milik
    // mesin yang mana.
    const mariadbHeading = document.createElement("h4");
    mariadbHeading.className = "backup-engine";
    mariadbHeading.textContent = engineLabel("mysql");
    const backupRow = document.createElement("div");
    backupRow.className = "setup-row";
    const backupButton = actionButton("Back up MariaDB now", () => {
      if (!access || !access.ready) {
        return;
      }
      void (async () => {
        backupButton.disabled = true;
        backupStatus.textContent = "Writing the backup...";
        try {
          const path = await call<string>("backup_now", { engine: "mysql", database: access.database });
          // Nama berkas dan ukurannya diambil dari daftar backup, bukan disusun
          // dari path: ukuran hanya diketahui backend, dan nama berkas di
          // manifest adalah yang benar-benar tercatat.
          const berkas = path.split(/[\\/]/).pop() ?? path;
          let ukuran = "";
          try {
            const daftar = await invoke<BackupEntry[]>("list_backups");
            const entri = (Array.isArray(daftar) ? daftar : []).find((item) => item.file === berkas);
            if (entri && typeof entri.byte_size === "number") {
              ukuran = ` (${formatBytes(entri.byte_size)})`;
            }
          } catch {
            // Daftar backup yang tidak terbaca tidak boleh menghapus kabar
            // bahwa backup-nya sendiri berhasil.
          }
          const kabar = `Backup written: ${berkas}${ukuran}`;
          banner(kabar, "success", path);
          backupStatus.textContent = `${kabar}. ${rotasi}`;
          await load();
        } catch {
          backupStatus.textContent = "The backup was not written; see the message below.";
        } finally {
          backupButton.disabled = false;
        }
      })();
    });
    if (!access || !access.ready) {
      backupButton.disabled = true;
      backupButton.title = "Start MariaDB once so Larasan creates its database";
    } else {
      backupButton.title = `Write a .sql dump of ${access.database} to data/backups`;
    }
    // phpMyAdmin dibuka dari sini karena di panel inilah pengguna sedang
    // mengurus database. Tombolnya selalu aktif: "belum terpasang" dan
    // "MariaDB belum menyala" adalah keadaan yang bisa berubah, dan backend
    // sudah menjelaskannya dengan kalimat sendiri. Pesan itu ditampilkan apa
    // adanya lewat call().
    const phpmyadmin = actionButton("Open phpMyAdmin", () => {
      void (async () => {
        phpmyadmin.disabled = true;
        try {
          const url = await call<string>("open_phpmyadmin");
          banner(`phpMyAdmin opened at ${url}`, "success", url);
        } catch {
          // call() sudah menampilkan penolakan backend apa adanya.
        } finally {
          phpmyadmin.disabled = false;
        }
      })();
    });
    phpmyadmin.title = "Open phpMyAdmin in the browser, connected to this MariaDB";
    // Kedua tombol duduk berdampingan di ujung kiri baris, bukan terpisah di
    // dua ujung.
    const backupActions = document.createElement("span");
    backupActions.className = "setup-actions";
    backupActions.append(backupButton, phpmyadmin);
    backupRow.appendChild(backupActions);
    body.append(backupHeading, mariadbHeading, backupStatus, backupRow);

    // PostgreSQL punya dump sendiri (pg_dump dari komponen yang terpasang).
    // Tanpa baris ini panel Database menampilkan PostgreSQL seolah tidak bisa
    // di-backup, padahal tahap 3 menjanjikannya.
    if (pgAccess) {
      const pgHeading = document.createElement("h4");
      pgHeading.className = "backup-engine";
      pgHeading.textContent = engineLabel("postgres");
      // Kalimat penjelas ini TIDAK diganti oleh pesan berhasil: pengguna yang
      // baru selesai membuat backup tetap harus bisa membaca apa yang barusan
      // terjadi dan apa yang Larasan lakukan dengan berkasnya.
      const pgDasar = pgAccess.ready
        ? `Backs up ${pgAccess.database} with pg_dump to data/backups as a .sql file. ${rotasi}`
        : "The PostgreSQL sample database has not been created yet, so there is nothing to back up. Create it above, then come back.";
      const pgBackupStatus = document.createElement("p");
      pgBackupStatus.className = "panel-note";
      pgBackupStatus.textContent = pgDasar;
      const pgBackupRow = document.createElement("div");
      pgBackupRow.className = "setup-row";
      const pgBackupButton = actionButton("Back up PostgreSQL now", () => {
        if (!pgAccess.ready) {
          return;
        }
        void (async () => {
          pgBackupButton.disabled = true;
          pgBackupStatus.textContent = "Writing the PostgreSQL backup...";
          try {
            const path = await call<string>("backup_now", { engine: "postgres", database: pgAccess.database });
            const berkas = path.split(/[\\/]/).pop() ?? path;
            let ukuran = "";
            try {
              const daftar = await invoke<BackupEntry[]>("list_backups");
              const entri = (Array.isArray(daftar) ? daftar : []).find((item) => item.file === berkas);
              if (entri && typeof entri.byte_size === "number") {
                ukuran = ` (${formatBytes(entri.byte_size)})`;
              }
            } catch {
              // Daftar backup yang tidak terbaca tidak boleh menghapus kabar
              // bahwa backup-nya sendiri berhasil.
            }
            const kabar = `PostgreSQL backup written: ${berkas}${ukuran}`;
            banner(kabar, "success", path);
            // Pesan berhasil DITAMBAHKAN ke penjelasan, bukan menggantikannya.
            pgBackupStatus.textContent = `${kabar}. ${pgDasar}`;
            await load();
          } catch {
            // call() sudah menampilkan galat backend apa adanya; kalau pg_dump
            // tidak ada, kalimatnya menyebut program yang tidak ditemukan.
            pgBackupStatus.textContent = "The PostgreSQL backup was not written; see the message below.";
          } finally {
            pgBackupButton.disabled = false;
          }
        })();
      });
      if (!pgAccess.ready) {
        pgBackupButton.disabled = true;
        pgBackupButton.title = "Create the PostgreSQL sample database first";
      } else {
        pgBackupButton.title = `Write a .sql dump of ${pgAccess.database} with pg_dump to data/backups`;
      }
      pgBackupRow.appendChild(pgBackupButton);
      body.append(pgHeading, pgBackupStatus, pgBackupRow);
    }

    const heading = document.createElement("h3");
    heading.className = "help-heading";
    heading.textContent = "Restore from a backup";
    const status = document.createElement("p");
    status.className = "panel-note";
    status.textContent = "Reading the list of backups in data/backups...";
    const list = document.createElement("div");
    list.className = "setup-list";
    body.append(heading, status, list);

    // B-20: pemulihan paksa. Tombol menyebut berkasnya, dan dialog menyebut
    // berkas serta meminta nama database tujuan SEBELUM apa pun dijalankan;
    // tanpa nama database, pemulihan tidak berjalan.
    const renderRusak = (rusak: ManifestCadanganView): void => {
      list.innerHTML = "";
      status.textContent =
        `Larasan cannot read the backup manifest: ${rusak.sebab}. ` +
        "The backup files themselves are intact. Restore one by naming the database it belongs to; Larasan checks the file before it overwrites anything.";
      if (rusak.berkas.length === 0) {
        const kosong = document.createElement("p");
        kosong.className = "panel-note";
        kosong.textContent =
          "There are no .sql files in data/backups either, so there is nothing to restore from here.";
        list.appendChild(kosong);
        return;
      }
      for (const berkas of rusak.berkas) {
        const row = document.createElement("div");
        row.className = "setup-row";
        const nama = document.createElement("span");
        nama.className = "setup-state";
        nama.textContent = `${berkas.file} · ${formatBytes(berkas.byte_size ?? 0)}`;
        const actions = document.createElement("span");
        actions.className = "setup-actions";
        const paksa = actionButton("Restore anyway...", () => {
          void (async () => {
            const answer = await askForm(
              "Restore without the manifest",
              [
                {
                  key: "database",
                  label: "Database this file belongs to",
                  hint:
                    `Restoring ${berkas.file} overwrites the current contents of the database you name here. ` +
                    "Larasan cannot read the manifest, so it cannot tell which database that is; the file itself is checked before anything is overwritten. " +
                    "The current contents are saved to a new backup first, and the restored data cannot be undone.",
                  validate: (raw: string) => {
                    const tujuan = raw.trim();
                    if (tujuan === "") {
                      return "Type the database name. Without it Larasan cannot tell what to overwrite.";
                    }
                    if (!/^[A-Za-z0-9_]+$/.test(tujuan)) {
                      return "Use letters, digits and underscores only.";
                    }
                    return null;
                  },
                },
              ],
              "Restore anyway",
            );
            if (answer === null) {
              return;
            }
            const database = String(answer.database ?? "").trim();
            paksa.disabled = true;
            try {
              const report = await call<RestoreReport>("restore_database_paksa", {
                database,
                dump: berkas.path,
                confirmed: true,
              });
              const adaUkuran =
                typeof report.safety_bytes === "number" && report.safety_bytes > 0;
              const safety =
                report.safety_backup && adaUkuran
                  ? `The previous contents are saved in ${report.safety_backup} (${formatBytes(report.safety_bytes ?? 0)}).`
                  : "Larasan could not confirm a safety backup, so check the database before relying on it.";
              banner(
                `Restored ${report.database} from ${fileName(report.dump)}. ${safety}`,
                "success",
                report.dump,
              );
              if (panelIs("Database")) {
                await load();
              }
            } catch {
              // call() sudah menampilkan galatnya apa adanya.
              paksa.disabled = false;
            }
          })();
        });
        actions.appendChild(paksa);
        row.append(nama, actions);
        list.appendChild(row);
      }
    };

    const load = async (): Promise<void> => {
      try {
        // B-20: manifest rusak membuat daftar biasa kosong, padahal berkasnya
        // utuh. Tawarkan jalur paksa, bukan "belum ada backup".
        const rusak = await invoke<ManifestCadanganView | null>("manifest_cadangan");
        if (rusak && rusak.sebab) {
          renderRusak(rusak);
          return;
        }
        const entries = await invoke<BackupEntry[]>("list_backups");
        render(Array.isArray(entries) ? entries : []);
      } catch (error) {
        // Keadaan galat juga menyebut langkah berikutnya, bukan hanya sebabnya.
        status.textContent =
          `Larasan could not read the list of backups in data/backups: ${String(error)}. ` +
          "Check that the folder exists and can be read, or make a new backup from MySQL > Backup database.";
      }
    };

    // Pemulihan didukung untuk MariaDB dan PostgreSQL. Mesin yang tidak
    // dikenal tetap dikeluarkan dari daftar, dan sebabnya dikatakan di layar:
    // menawarkan sesuatu yang pasti gagal sesudah diklik bukan pilihan.
    const bisaDipulihkan = (entry: BackupEntry): boolean =>
      entry.engine === "mysql" || entry.engine === "postgres";
    // Berkas kosong atau hilang tidak ditawarkan sama sekali: memulihkannya
    // selesai tanpa galat, tidak mengubah apa pun, dan pemakai mengira datanya
    // sudah kembali. Itu kebohongan yang baru ketahuan saat datanya dibutuhkan.
    const berukuran = (entry: BackupEntry): boolean =>
      typeof entry.byte_size === "number" && entry.byte_size > 0;
    const render = (entries: BackupEntry[]): void => {
      list.innerHTML = "";
      const entriBisa = entries.filter((entry) => bisaDipulihkan(entry) && berukuran(entry));
      const entriLain = entries.filter((entry) => !bisaDipulihkan(entry));
      const entriKosong = entries.filter((entry) => bisaDipulihkan(entry) && !berukuran(entry));
      const catatanMesinLain = entriLain.length === 0
        ? ""
        : ` ${entriLain.length} backup from an unknown database engine (${[...new Set(entriLain.map((entry) => engineLabel(entry.engine)))].join(", ")}) ${entriLain.length === 1 ? "is" : "are"} kept in data/backups but not offered here.`;
      const catatanKosong = entriKosong.length === 0
        ? ""
        : ` ${entriKosong.length} backup file${entriKosong.length === 1 ? " is" : "s are"} empty or missing (${entriKosong.map((entry) => entry.file).join(", ")}), so ${entriKosong.length === 1 ? "it is" : "they are"} not offered: restoring an empty file would finish without restoring anything.`;
      if (entriBisa.length === 0) {
        status.textContent =
          (entries.length === 0
            ? "There are no backups in data/backups yet. Make one from MariaDB > Back up MariaDB now, then restore it here."
            : "There is nothing here that Larasan can restore yet.") + catatanMesinLain + catatanKosong;
        return;
      }
      status.textContent =
        "Restoring a backup overwrites the database it belongs to. Larasan saves the current contents to a new backup first." +
        catatanMesinLain + catatanKosong;
      const sorted = [...entriBisa].sort((left, right) => right.created_at - left.created_at);
      const row = document.createElement("div");
      row.className = "setup-row";
      const select = document.createElement("select");
      select.setAttribute("aria-label", "Backup file");
      for (const entry of sorted) {
        const option = document.createElement("option");
        option.value = entry.file;
        // Ukuran selalu ditampilkan kalau backend mengirimnya, termasuk
        // "0 bytes": berkas kosong atau hilang harus terlihat apa adanya,
        // bukan disembunyikan seperti berkas normal.
        const size = typeof entry.byte_size === "number" ? ` · ${formatBytes(entry.byte_size)}` : "";
        option.textContent = `${entry.file} · ${engineLabel(entry.engine)} · ${backupTime(entry.created_at)}${size}`;
        select.appendChild(option);
      }
      const target = document.createElement("span");
      target.className = "setup-state";
      const current = (): BackupEntry =>
        sorted.find((entry) => entry.file === select.value) ?? sorted[0];
      // describe() mematikan tombol Restore dan mengisi peringatan, jadi ia
      // baru dipasang dan dipanggil setelah keduanya dibuat di bawah.

      const actions = document.createElement("span");
      actions.className = "setup-actions";
      const restore = actionButton("Restore...", () => {
        void (async () => {
          const entry = current();
          // Penjaga kedua: daftar sudah menyaring, tetapi jalur ini tidak boleh
          // pernah mengirim mesin yang tidak didukung, apa pun yang terjadi di
          // layar.
          if (entry.engine !== "mysql" && entry.engine !== "postgres") {
            return;
          }
          if (!(typeof entry.byte_size === "number" && entry.byte_size > 0)) {
            return;
          }
          const answer = await askForm(
            "Restore database",
            [
              {
                key: "database",
                label: `Type ${entry.database} to confirm`,
                hint: `Restoring ${entry.file} overwrites the current contents of database ${entry.database}. Larasan saves the current contents to a new backup first, and the restored data cannot be undone.`,
                validate: (raw) =>
                  raw.trim() === entry.database
                    ? null
                    : `Type ${entry.database} exactly to confirm.`,
              },
            ],
            "Restore",
          );
          if (answer === null) {
            return;
          }
          restore.disabled = true;
          try {
            const report = await call<RestoreReport>("restore_database", {
              engine: entry.engine,
              database: entry.database,
              dump: entry.path,
              confirmed: true,
            });
            // Hasil dilaporkan apa adanya, termasuk saat engine tidak menulis
            // cadangan pengaman.
            // Kalimat ini hanya boleh menunjuk berkas yang backend benar-benar
            // tulis dan ukur. Path tanpa ukuran belum membuktikan apa pun.
            const adaUkuran =
              typeof report.safety_bytes === "number" && report.safety_bytes > 0;
            const safety =
              report.safety_backup && adaUkuran
                ? `The previous contents are saved in ${report.safety_backup} (${formatBytes(report.safety_bytes ?? 0)}).`
                : "Larasan could not confirm a safety backup, so check the database before relying on it.";
            banner(
              `Restored ${report.database} from ${fileName(report.dump)}. ${safety}`,
              "success",
              report.dump,
            );
            if (panelIs("Database")) {
              openDatabase();
            }
          } catch {
            // call() sudah menampilkan galatnya apa adanya, termasuk saat
            // cadangan pengaman gagal dan restore dibatalkan.
            restore.disabled = false;
          }
        })();
      });
      actions.appendChild(restore);
      const peringatan = document.createElement("p");
      peringatan.className = "panel-note";
      peringatan.setAttribute("role", "status");
      // Berkas kosong atau hilang tidak bisa dipulihkan: tombolnya dimatikan
      // dengan alasan yang terbaca, bukan dibiarkan gagal sesudah diklik.
      // Dipasang sesudah `restore` ada, karena describe() menyentuhnya.
      const describe = (): void => {
        const entry = current();
        const kosong = !(typeof entry.byte_size === "number" && entry.byte_size > 0);
        restore.disabled = kosong;
        restore.title = kosong
          ? `${entry.file} is empty or missing, so there is nothing to restore from it.`
          : "";
        target.textContent = `target database: ${entry.database} (${engineLabel(entry.engine)})`;
        // Peringatan berkas kosong/hilang ditaruh di barisnya sendiri: kalau
        // ditempel di keterangan target, baris itu melar dan tombol Restore
        // terpotong di jendela sempit.
        peringatan.textContent = kosong
          ? `${entry.file} is empty or missing, so there is nothing to restore from it.`
          : "";
        peringatan.classList.toggle("hidden", !kosong);
      };
      select.addEventListener("change", describe);
      describe();
      row.append(select, target, actions);
      list.append(row, peringatan);
    };

    void load();
  });
}

// ---------------------------------------------------------------- profil

async function loadProfiles(): Promise<void> {
  try {
    profiles = await invoke<Profile[]>("profiles");
    profilesError = "";
  } catch (error) {
    profiles = [];
    profilesError = String(error);
  }
}

// Profil aktif diturunkan dari keadaan sekarang: semua service profil berjalan,
// dan web server serta versi PHP-nya sama dengan pengaturan yang dipakai.
// Profil dengan service terbanyak menang kalau beberapa cocok bersamaan
// (Minimal cocok setiap kali MySQL berjalan).
// Profil dianggap berjalan kalau semua layanannya menyala.
function profileRunning(profile: Profile): boolean {
  if (profile.services.length === 0) {
    return false;
  }
  const running = new Set(
    (snapshot?.services ?? []).filter((service) => service.running).map((service) => service.id),
  );
  return profile.services.every((id) => running.has(id));
}

function activeProfile(list: Profile[]): Profile | null {
  const running = new Set(
    (snapshot?.services ?? []).filter((service) => service.running).map((service) => service.id),
  );
  const webServer = snapshot?.settings.web_server ?? null;
  const phpVersion = snapshot?.components.find((item) => item.id === "php")?.active ?? null;
  const matches = list.filter((profile) => {
    if (profile.web_server && profile.web_server !== webServer) {
      return false;
    }
    if (profile.php_version && profile.php_version !== phpVersion) {
      return false;
    }
    return profile.services.length > 0 && profile.services.every((id) => running.has(id));
  });
  if (matches.length === 0) {
    return null;
  }
  return [...matches].sort((left, right) => right.services.length - left.services.length)[0];
}

function profileReportText(name: string, report: ActionReport): { text: string; kind: BannerKind } {
  const parts: string[] = [];
  if (report.stopped && report.stopped.length) {
    parts.push(`stopped ${report.stopped.join(", ")}`);
  }
  if (report.started.length) {
    parts.push(`started ${report.started.join(", ")}`);
  }
  if (report.skipped.length) {
    parts.push(`skipped ${report.skipped.join(", ")}`);
  }
  if (report.failed.length) {
    parts.push(`failed ${report.failed.join("; ")}`);
  }
  if (parts.length === 0) {
    return { text: `Profile ${name} started. Nothing needed starting.`, kind: "success" };
  }
  return {
    text: `Profile ${name}: ${parts.join("; ")}.`,
    kind: report.failed.length ? "error" : report.skipped.length ? "info" : "success",
  };
}

async function startProfile(name: string): Promise<void> {
  const kerja = kabarKerja(`Working... starting ${name}`);
  try {
    const report = await call<ActionReport>("start_profile", { name, urutan: urutanLayanan() });
    selesaiKerja(kerja);
    const { text, kind } = profileReportText(name, report);
    banner(text, kind, report.notes.join(" | "));
  } catch {
    // call() sudah menampilkan galatnya apa adanya.
    return;
  }
  await refresh();
  if (panelIs("Profiles")) {
    openProfiles();
  }
}

// Menu profil di bawah Tools: nama profil yang sedang aktif diberi tanda centang.
function profileMenu(): MenuNode[] {
  if (profiles.length === 0) {
    return [{ label: "No profiles available", action: openProfiles }];
  }
  const active = activeProfile(profiles);
  return profiles.map((profile) => ({
    label: profile.name,
    check: active?.name === profile.name,
    action: () => void startProfile(profile.name),
  }));
}

function openProfiles(): void {
  openPanel("Profiles", (body) => {
    const active = activeProfile(profiles);
    const status = document.createElement("p");
    status.className = "panel-status";
    status.textContent = active
      ? `Active profile: ${active.name}.`
      : "No profile matches the services that are running now.";
    const note = document.createElement("p");
    note.className = "panel-note";
    note.textContent = active
      ? "A profile is active when every service it lists is running and its web server and PHP version match the current settings."
      : "Starting a profile applies the web server and PHP version it names, then starts its services. A service that is not installed is reported as skipped.";
    // C-02: profil Node dan Python tidak disediakan karena Larasan tidak bisa
    // menyalakan layanan Node.js atau Python (profiles::alasan_hapus). Tempat
    // orang mencarinya adalah panel ini, jadi di sini kalimatnya, lengkap
    // dengan jalan yang benar-benar tersedia: Procfile situs.
    const nodeNote = document.createElement("p");
    nodeNote.className = "panel-note";
    nodeNote.textContent =
      "Node.js and Python profiles are not provided: Larasan cannot start Node.js or Python services. To run a Node.js or Python app, put it in www and start it from that site's Procfile; Larasan runs the command written there.";
    body.append(status, note, nodeNote);

    if (profiles.length === 0) {
      const empty = document.createElement("p");
      empty.className = "panel-note";
      empty.textContent = profilesError
        ? `Larasan could not read the profiles: ${profilesError}`
        : "Larasan has no profiles to show.";
      body.appendChild(empty);
      return;
    }

    const list = document.createElement("div");
    list.className = "setup-list";
    for (const profile of profiles) {
      const row = document.createElement("div");
      row.className = "setup-row";
      const name = document.createElement("span");
      name.className = "setup-name";
      name.textContent = profile.name;
      const state = document.createElement("span");
      state.className = "setup-state";
      const bits = [profile.description, `services: ${profile.services.join(", ")}`];
      if (profile.web_server) {
        bits.push(`web server: ${webServerLabel(profile.web_server)}`);
      }
      if (profile.php_version) {
        bits.push(`PHP ${profile.php_version}`);
      }
      // Profil lama bisa menyebut layanan yang tidak bisa dinyalakan Larasan
      // (node, python, postgres dari versi sebelumnya). Barisnya harus
      // mengatakannya, dan Start-nya tidak boleh menawarkan sesuatu yang pasti
      // gagal.
      // Yang menentukan "tidak didukung" adalah kemampuan Larasan menjalankan
      // layanan itu, bukan apakah komponennya sedang terpasang dan bukan apakah
      // layanannya sedang punya baris. Dulu daftar ini diambil dari
      // snapshot.services, yang hanya memuat layanan yang punya program, jadi
      // nginx yang terpasang pun dilaporkan "not supported" asal ia bukan web
      // server yang sedang dipakai.
      const DIDUKUNG = new Set(["apache", "nginx", "php", "mysql", "postgres"]);
      const takDidukung = profile.services.filter((id) => !DIDUKUNG.has(id));
      if (takDidukung.length > 0) {
        bits.push(`not supported: ${takDidukung.join(", ")}`);
      }
      state.textContent = bits.join(" · ");
      const actions = document.createElement("span");
      actions.className = "setup-actions";
      // Berpindah, bukan menumpuk: service yang menyala dan tidak ada di
      // profil ini akan dihentikan backend. Daftarnya ditampilkan lebih dulu,
      // sekali, supaya pengguna tahu apa yang berhenti sebelum menekan tombol.
      const menyalaSekarang = (snapshot?.services ?? [])
        .filter((service) => service.running)
        .map((service) => service.id);
      const akanBerhenti = menyalaSekarang.filter((id) => !profile.services.includes(id));
      const akanMenyala = profile.services.filter((id) => !menyalaSekarang.includes(id));
      const konfirmasi = document.createElement("div");
      konfirmasi.className = "profile-switch-confirm hidden";
      konfirmasi.setAttribute("role", "note");
      const ringkas = document.createElement("p");
      ringkas.className = "panel-note";
      ringkas.textContent =
        `Switch to ${profile.name}: ` +
        `stops ${akanBerhenti.length ? akanBerhenti.join(", ") : "nothing"}; ` +
        `starts ${akanMenyala.length ? akanMenyala.join(", ") : "nothing"}.`;
      const lanjut = actionButton("Switch now", () => {
        lanjut.disabled = true;
        batal.disabled = true;
        void startProfile(profile.name);
      });
      const batal = actionButton("Cancel", () => {
        konfirmasi.classList.add("hidden");
        start.disabled = false;
      });
      konfirmasi.append(ringkas, lanjut, batal);

      const start = actionButton("Switch to this profile", () => {
        start.disabled = true;
        konfirmasi.classList.remove("hidden");
      });
      if (takDidukung.length > 0) {
        start.disabled = true;
        start.title = `Larasan cannot start ${takDidukung.join(", ")}, so this profile cannot run`;
      }
      actions.appendChild(start);
      row.appendChild(konfirmasi);

      // Editor profil. Validasi di sini sama dengan plan() di backend, supaya
      // pengguna melihat masalahnya saat mengisi, bukan setelah menekan Save.
      const editor = document.createElement("div");
      editor.className = "profile-editor hidden";
      const namaInput = document.createElement("input");
      namaInput.value = profile.name;
      namaInput.setAttribute("aria-label", `Name of profile ${profile.name}`);
      namaInput.title = "A profile keeps its name; save a new one instead of renaming.";
      const layananBox = document.createElement("span");
      layananBox.className = "profile-services";
      const dikenalSemua = new Set((snapshot?.services ?? []).map((service) => service.id));
      const pilihanLayanan = [...new Set([...dikenalSemua, ...profile.services])].sort();
      const centang = new Map<string, HTMLInputElement>();
      for (const id of pilihanLayanan) {
        const label = document.createElement("label");
        const kotak = document.createElement("input");
        kotak.type = "checkbox";
        kotak.checked = profile.services.includes(id);
        centang.set(id, kotak);
        label.append(kotak, document.createTextNode(` ${id}`));
        layananBox.appendChild(label);
      }
      const webPilih = document.createElement("select");
      webPilih.setAttribute("aria-label", `Web server for ${profile.name}`);
      for (const [nilai, teks] of [["", "no web server"], ["apache", "Apache"], ["nginx", "Nginx"]]) {
        const opsi = document.createElement("option");
        opsi.value = nilai;
        opsi.textContent = teks;
        webPilih.appendChild(opsi);
      }
      webPilih.value = profile.web_server ?? "";
      const versiInput = (label: string, nilai?: string | null): HTMLInputElement => {
        const input = document.createElement("input");
        input.placeholder = label;
        input.value = nilai ?? "";
        input.setAttribute("aria-label", `${label} version for ${profile.name}`);
        return input;
      };
      const phpInput = versiInput("PHP", profile.php_version);
      const mysqlInput = versiInput("MariaDB", profile.mysql_version);
      const pgInput = versiInput("PostgreSQL", profile.postgres_version);
      const editorGalat = document.createElement("p");
      editorGalat.className = "field-error";
      editorGalat.setAttribute("role", "alert");
      const simpan = actionButton("Save", () => {
        const problems: string[] = [];
        const nama = namaInput.value.trim();
        const layanan = pilihanLayanan.filter((id) => centang.get(id)?.checked);
        if (nama === "") {
          problems.push("A profile needs a name.");
        }
        if (layanan.length === 0) {
          problems.push("A profile needs at least one service.");
        }
        const web = webPilih.value;
        if (web !== "" && !layanan.includes(web)) {
          problems.push(`The web server (${web}) must be one of the profile's services.`);
        }
        const versi: Record<string, string | null> = {};
        for (const [kunci, input, label] of [
          ["php_version", phpInput, "PHP"],
          ["mysql_version", mysqlInput, "MariaDB"],
          ["postgres_version", pgInput, "PostgreSQL"],
        ] as Array<[string, HTMLInputElement, string]>) {
          const teks = input.value.trim();
          if (teks === "") {
            versi[kunci] = null;
            continue;
          }
          if (!/^\d+(\.\d+){1,2}$/.test(teks)) {
            problems.push(`${label} version must look like 8.3.14, not "${teks}".`);
          }
          versi[kunci] = teks;
        }
        for (const [id, kunci, label] of [
          ["mysql", "mysql_version", "MariaDB"],
          ["postgres", "postgres_version", "PostgreSQL"],
        ] as Array<[string, string, string]>) {
          if (versi[kunci] !== null && !layanan.includes(id)) {
            problems.push(`${label} ${versi[kunci]} is pinned, so ${id} must be one of the services.`);
          }
        }
        editorGalat.textContent = problems.join(" ");
        if (problems.length > 0) {
          return;
        }
        simpan.disabled = true;
        void (async () => {
          try {
            await call("save_profile", {
              name: profile.name,
              profile: {
                name: nama,
                description: profile.description,
                services: layanan,
                web_server: web === "" ? null : web,
                php_version: versi.php_version,
                mysql_version: versi.mysql_version,
                postgres_version: versi.postgres_version,
              },
            });
            banner(`Profile ${profile.name} saved.`, "success");
            await loadProfiles();
            openProfiles();
          } catch {
            // call() sudah menampilkan galatnya apa adanya.
            simpan.disabled = false;
          }
        })();
      });
      const batalEdit = actionButton("Cancel", () => {
        editor.classList.add("hidden");
        editorGalat.textContent = "";
      });
      editor.append(namaInput, layananBox, webPilih, phpInput, mysqlInput, pgInput, editorGalat, simpan, batalEdit);
      const edit = actionButton("Edit", () => {
        editor.classList.remove("hidden");
      });
      actions.appendChild(edit);
      // Menghapus profil yang sedang berjalan ditolak backend; tombolnya mati
      // di sini supaya pengguna tidak menekan sesuatu yang pasti ditolak.
      const hapus = actionButton("Delete", () => {
        hapus.disabled = true;
        void (async () => {
          try {
            await call("delete_profile", { name: profile.name });
            banner(`Profile ${profile.name} deleted.`, "success");
            await loadProfiles();
            openProfiles();
          } catch {
            hapus.disabled = false;
          }
        })();
      });
      if (profile.bawaan === true) {
        hapus.disabled = true;
        hapus.title = `${profile.name} is built in, so it cannot be deleted; change its contents instead.`;
      } else if (profileRunning(profile)) {
        hapus.disabled = true;
        hapus.title = `Stop ${profile.name} before deleting it.`;
      }
      actions.appendChild(hapus);
      row.appendChild(editor);
      // Profil yang layanannya menyala mendapat tombol Stop di baris yang
      // sama; cara profil dinyalakan tidak berubah.
      if (profileRunning(profile)) {
        const stop = actionButton("Stop profile", () => {
          stop.disabled = true;
          void (async () => {
            // Tidak ada yang dihentikan tanpa konfirmasi: stop_profile hanya
            // menyentuh layanan yang tercantum di profil ini, jadi nama profil
            // dan daftar layanannya disebut lebih dulu, termasuk layanan yang
            // juga dipakai profil lain yang sedang berjalan.
            const shared = profile.services.filter((id) =>
              profiles.some(
                (other) =>
                  other.name !== profile.name &&
                  profileRunning(other) &&
                  other.services.includes(id),
              ),
            );
            const others = profiles
              .filter(
                (other) =>
                  other.name !== profile.name &&
                  profileRunning(other) &&
                  other.services.some((id) => profile.services.includes(id)),
              )
              .map((other) => other.name);
            const lines = [`Stopping ${profile.name} stops: ${profile.services.join(", ")}.`];
            if (shared.length > 0) {
              lines.push(
                `${shared.join(", ")} ${shared.length === 1 ? "is" : "are"} also used by ${others.join(", ")}, so ${shared.length === 1 ? "it" : "they"} will stop too.`,
              );
            }
            const answer = await askForm(
              `Stop profile ${profile.name}`,
              [
                {
                  key: "name",
                  label: `Type ${profile.name} to confirm`,
                  hint: lines.join(" "),
                  validate: (raw) =>
                    raw.trim() === profile.name
                      ? null
                      : `Type ${profile.name} exactly to confirm.`,
                },
              ],
              "Stop profile",
            );
            if (answer === null) {
              stop.disabled = false;
              return;
            }
            try {
              const report = await call<ActionReport>("stop_profile", { name: profile.name, urutan: urutanLayanan() });
              const text = reportText(report, "stopped");
              if (text) {
                banner(text, report.failed.length ? "error" : "success");
              }
              await refresh();
              if (panelIs("Profiles")) {
                openProfiles();
              }
            } catch {
              // call() sudah menampilkan galatnya apa adanya.
            } finally {
              stop.disabled = false;
            }
          })();
        });
        stop.title = `Stop the services this profile started (${profile.services.join(", ")})`;
        actions.appendChild(stop);
      }
      row.append(name, state, actions);
      list.appendChild(row);
    }
    body.appendChild(list);
  });
}

function openHelp(): void {
  openPanel("Help", (body) => {
    const sections: Array<[string, string]> = [
      ["Right-click menu", "Right-click anywhere in the window to open the menu at the pointer. Inside a text box or a log the normal copy and paste menu appears instead."],
      ["Keyboard", "Tab moves between buttons. With the menu open, the arrow keys move, Right opens a submenu, Left closes it, Enter runs the item, and Escape closes the menu."],
      ["Services", "The switch on each row starts or stops that service. Stop and Start in the menu act on every service at once."],
      ["Sites", "Projects live in www. Use Tools > Set up components to install PHP and the web server, and www > Sites to pause or open a site."],
      ["Log and php.ini", "Tools > Log follows the service log. PHP > php.ini shows the file read only; edit it from the etc folder and restart PHP."],
      ["Updates", "The arrow button in the top right asks GitHub for the newest release."],
    ];
    for (const [title, text] of sections) {
      const heading = document.createElement("h3");
      heading.textContent = title;
      heading.className = "help-heading";
      const paragraph = document.createElement("p");
      paragraph.className = "panel-note";
      paragraph.textContent = text;
      body.append(heading, paragraph);
    }
  });
}

function openAbout(): void {
  openPanel("About Larasan", (body) => {
    const current = snapshot;
    const rows: Array<[string, string]> = [
      ["Version", VERSION],
      ["Root folder", current?.root ?? "unknown"],
      ["Hosts file", current?.hosts_path ?? "unknown"],
      ["Administrator", current?.elevated ? "yes" : "no"],
      ["Web server", current?.settings.web_server ?? "unknown"],
      ["PHP", current?.components.find((item) => item.id === "php")?.active ?? "not installed"],
      ["MariaDB", current?.components.find((item) => item.id === "mariadb")?.active ?? "not installed"],
    ];
    const list = document.createElement("div");
    list.className = "setup-list";
    for (const [label, value] of rows) {
      const row = document.createElement("div");
      row.className = "setup-row";
      const name = document.createElement("span");
      name.className = "setup-name";
      name.textContent = label;
      const state = document.createElement("span");
      state.className = "setup-state";
      state.textContent = value;
      row.append(name, state);
      list.appendChild(row);
    }
    const note = document.createElement("p");
    note.className = "panel-note";
    note.textContent = "Larasan manages a web server, PHP and databases in a single portable folder.";
    body.append(note, list);
  });
}

// ---------------------------------------------------------------- refresh

// Kata kerja di banner mengikuti aksi yang benar-benar dijalankan. Backend
// memakai `started` untuk setiap layanan yang disentuh, termasuk yang baru
// dihentikan, jadi UI tidak boleh menuliskan "started:" untuk aksi stop:
// "Stop all" pernah melaporkan layanan yang dihentikan sebagai "started".
function reportText(report: ActionReport, done = "started"): string {
  const parts: string[] = [];
  if (report.started.length) {
    parts.push(`${done}: ${report.started.join(", ")}`);
  }
  if (report.skipped.length) {
    parts.push(`skipped: ${report.skipped.join(", ")}`);
  }
  if (report.failed.length) {
    parts.push(`failed: ${report.failed.join(" | ")}`);
  }
  for (const note of report.notes ?? []) {
    parts.push(note);
  }
  return parts.join("\n");
}

let setupPrompted = false;

const ACTION_BUTTONS = [
  "menu-button",
  "btn-help",
  "btn-question",
  "btn-preferences",
  "btn-update",
];

/// Tombol dan kolom yang hanya berguna kalau data sudah terbaca.
///
/// Saat kartu galat tampil, ketiganya pasti gagal: pencarian menyaring daftar
/// yang tidak ada, Sync menyegarkan data yang gagal dibaca, dan New site butuh
/// data folder yang sedang tidak terbaca. Tombol yang pasti gagal lebih buruk
/// daripada tombol yang tidak ada.
const DATA_ACTIONS = ["btn-sync", "btn-new-site"];
const DATA_SEARCH = "site-search";
const ALASAN_TANPA_DATA = "Larasan has no data loaded yet";

function setDataActionsEnabled(enabled: boolean): void {
  for (const id of DATA_ACTIONS) {
    const node = document.getElementById(id);
    if (node instanceof HTMLButtonElement) {
      node.disabled = !enabled;
      if (enabled) {
        node.removeAttribute("title");
      } else {
        node.title = ALASAN_TANPA_DATA;
      }
    }
  }
  const cari = document.getElementById(DATA_SEARCH);
  if (cari instanceof HTMLInputElement) {
    cari.disabled = !enabled;
    if (enabled) {
      cari.removeAttribute("title");
    } else {
      cari.title = ALASAN_TANPA_DATA;
    }
  }
}

function setActionsEnabled(enabled: boolean): void {
  for (const id of ACTION_BUTTONS) {
    const node = document.getElementById(id);
    if (node instanceof HTMLButtonElement) {
      node.disabled = !enabled;
    }
  }
}

// Alasan yang harus terlihat setelah tombol pemulihan ditekan. Diisi sebelum
// percobaan dijalankan, lalu dipakai renderFatalError untuk menulis satu baris
// di bawah tombol. Tanpa ini, percobaan yang gagal lagi menghasilkan layar yang
// sama persis seperti sebelumnya: pengguna tidak bisa membedakan "tombolku
// tidak bekerja" dari "masih gagal", padahal perintahnya benar-benar jalan.
let fatalRetry: "retry" | "defaults" | null = null;

// Keadaan galat: jendela tidak boleh kosong dengan pesan teknis mentah dan
// tombol yang tetap bisa ditekan.
/// L4: dua jalur yang sampai ke layar ini, dan kalimatnya harus berbeda.
///
/// "buka" = aplikasi dibuka dan pembacaan gagal: belum ada yang ditulis, jadi
/// "nothing was changed" benar. "bawaan" = pengguna menekan Start with default
/// settings: berkas lamanya sudah dipindahkan lebih dulu, jadi "nothing was
/// changed" salah, dan yang benar adalah menyebut ke mana berkasnya pergi.
type JalurGalat = "buka" | "bawaan";

/// L4: jalur yang sedang berlaku untuk kartu galat.
///
/// Sesudah pengguna menekan Start with default settings, refresh() berikutnya
/// bisa gagal lagi dan memanggil renderFatalError tanpa jalur. Tanpa penanda
/// ini kartu itu kembali memakai kalimat jalur "buka", sehingga nama berkas
/// karantina hanya tersisa di banner. Penanda dilepas begitu data berhasil
/// dibaca lagi.
let jalurFatal: JalurGalat = "buka";
let karantinaFatal: string | null = null;

function renderFatalError(
  message: string,
  jalur: JalurGalat = jalurFatal,
  karantina: string | null = karantinaFatal,
): void {
  snapshot = null;
  stopLogTimer();
  el("service-list").innerHTML = "";
  el("site-list").innerHTML = "";
  const box = el<HTMLDivElement>("dashboard-error");
  box.innerHTML = "";
  box.classList.remove("hidden");

  // Seluruh isi dashboard yang butuh data disembunyikan lewat kelas ini: kepala
  // Services dengan Stop all, kepala tabel situs, dan tombol yang pasti gagal
  // selama data belum terbaca.
  el("dashboard").classList.add("dashboard--fatal");
  const ringkasan = el("page-summary");
  ringkasan.textContent = "";
  setDataActionsEnabled(false);
  const title = document.createElement("h2");
  title.textContent = "Larasan could not read its data folder";
  const text = document.createElement("p");
  // L4: tidak ada kalimat yang mendorong pengguna menghapus berkasnya. Berkas
  // itu berisi daftar situs dan pengaturannya, jadi "may be damaged" membuat
  // satu klik menghapus pekerjaan seminggu.
  text.textContent =
    jalur === "bawaan"
      ? karantina === null
        ? "Larasan moved your old settings aside but could not open the new ones. Your old file is still in the data folder. Press Open data folder to see it, and keep it until Larasan opens again."
        : `Larasan moved your old settings aside to ${karantina} but could not open the new ones. Your old file is still in the data folder. Press Open data folder to see it, and keep it until Larasan opens again.`
      : "Your sites and settings are not loaded, and nothing was changed. Close any other copy of Larasan, then press Try again. If it still fails, open the data folder and check what is there.";
  const actions = document.createElement("div");
  actions.className = "dash-error-actions";
  const retry = document.createElement("button");
  retry.className = "primary";
  retry.textContent = "Try again";
  retry.addEventListener("click", () => {
    retry.disabled = true;
    retry.textContent = "Retrying...";
    fatalRetry = "retry";
    void refresh().finally(() => {
      fatalRetry = null;
      retry.disabled = false;
      retry.textContent = "Try again";
    });
  });
  const open = document.createElement("button");
  open.textContent = "Open data folder";
  open.addEventListener("click", () => {
    void call("open_path", { kind: "data" }).catch(() => undefined);
  });
  actions.append(retry, open);
  // Satu baris untuk alasan kegagalan percobaan sebelumnya. Disembunyikan
  // selama tidak ada yang perlu dikatakan, jadi layar galat yang baru muncul
  // tetap bersih.
  const reason = document.createElement("p");
  reason.className = "dash-error-reason";
  reason.setAttribute("role", "status");
  reason.hidden = true;
  // Berkas state yang rusak tidak boleh mengunci aplikasi: tawarkan membuka
  // dengan pengaturan bawaan, yang mengganti nama berkas lama lebih dulu.
  //
  // Yang berhak memutuskan adalah backend, bukan teks galatnya: kata "schema"
  // juga muncul untuk state yang ditulis Larasan versi lebih baru, dan untuk
  // keadaan itu pemulihan justru ditolak. Pemeriksaannya memakai invoke
  // langsung, bukan call(): layar ini baru saja membersihkan banner, dan
  // perintah yang tidak ada di build lama bukan urusan pengguna, jadi tombolnya
  // cukup tidak ditawarkan.
  void (async () => {
    let boleh = false;
    try {
      boleh = (await invoke<boolean>("can_start_with_defaults")) === true;
    } catch (error) {
      // Perintah yang tidak ada di build lama bukan urusan pengguna: tombolnya
      // cukup tidak ditawarkan. Kegagalan backend yang sebenarnya tidak boleh
      // hilang diam-diam, jadi sebabnya ditulis di baris status layar ini.
      const teks = String(error);
      if (!/not found|unknown command|not recognized/i.test(teks)) {
        reason.textContent = `The recovery option could not be checked: ${teks}`;
        reason.hidden = false;
      }
      boleh = false;
    }
    if (!boleh || !box.contains(actions)) {
      return;
    }
    const defaults = document.createElement("button");
    defaults.textContent = "Start with default settings";
    defaults.addEventListener("click", () => {
      defaults.disabled = true;
      defaults.textContent = "Starting...";
      call<Snapshot>("start_with_defaults")
        .then((next) => renderSnapshot(next))
        .catch((error: unknown) => {
          // call() sudah menaruh alasannya di banner, tetapi renderFatalError
          // membersihkan banner itu; tanpa baris alasan di bawah tombol,
          // penolakan backend hilang dari layar.
          fatalRetry = "defaults";
          // Backend mengirim objek { message, quarantine } untuk jalur ini.
          const isi = error as { message?: unknown; quarantine?: unknown } | string;
          const pesan = typeof isi === "string" ? isi : String(isi?.message ?? isi);
          const karantina =
            typeof isi === "object" && isi !== null && typeof isi.quarantine === "string"
              ? isi.quarantine
              : null;
          jalurFatal = "bawaan";
          karantinaFatal = karantina;
          renderFatalError(pesan, "bawaan", karantina);
        })
        .finally(() => {
          defaults.disabled = false;
          defaults.textContent = "Start with default settings";
        });
    });
    actions.append(defaults);
  })();
  const details = document.createElement("details");
  const summary = document.createElement("summary");
  summary.textContent = "Technical details";
  const pre = document.createElement("pre");
  pre.textContent = message;
  details.append(summary, pre);
  box.append(title, text, actions, reason, details);

  // C17: Menu, Help, About dan Preferences tetap bisa dipakai di layar ini.
  // Semuanya hanya membaca keadaan atau membuka penjelasan, tidak menyentuh
  // data folder yang sedang gagal dibaca. Yang dinonaktifkan hanya tombol yang
  // memerlukan data folder (periksa pembaruan, sync, situs baru).
  setActionsEnabled(false);
  for (const id of ["menu-button", "btn-help", "btn-question", "btn-preferences"]) {
    const node = document.getElementById(id) as HTMLButtonElement | null;
    if (node) {
      node.disabled = false;
    }
  }
  clearBanner();
  if (fatalRetry !== null) {
    const aksi = fatalRetry === "retry" ? "Trying again" : "Starting with default settings";
    const jam = new Date().toLocaleTimeString("en-GB", { hour12: false });
    reason.hidden = false;
    reason.textContent = `${aksi} failed at ${jam}: ${message}`;
    fatalRetry = null;
  }
  syncBannerSpace();
}

function renderSnapshot(next: Snapshot): void {
  snapshot = next;
  // C23: keadaan di belakang panel yang sedang terbuka baru saja berubah, jadi
  // panel itu dibangun ulang dari snapshot ini. Dulu panel hanya mendengarkan
  // fokus jendela, sehingga pengguna yang menekan Stop melihat panel beku.
  // Data terbaca lagi: kartu galat jalur bawaan tidak berlaku lagi.
  jalurFatal = "buka";
  karantinaFatal = null;
  el("dashboard-error").classList.add("hidden");
  el("dashboard").classList.remove("dashboard--fatal");
  setDataActionsEnabled(true);
  setActionsEnabled(true);
  applyTheme(next.settings.theme);

  const phpVersion = next.components.find((item) => item.id === "php")?.active ?? "";
  el("window-title").textContent =
    `Larasan 2026 v${VERSION} [default] php-${phpVersion || "-"} 127.0.0.1 ${next.root}`;

  renderServices(next.services);
  renderSites(next.sites);
  updateSummary();

  // "Start services when Larasan opens": backend membaca settings.autostart_on_launch
  // dan menjalankan start_all sendiri saat aplikasi dibuka (src-tauri/src/state.rs).
  // UI hanya menyimpan pilihannya, tidak menyalakan layanan lagi dari sini.

  if (!setupPrompted) {
    const installed = (id: string): boolean =>
      (next.components.find((item) => item.id === id)?.installed.length ?? 0) > 0;
    if (!installed("apache") || !installed("php") || !installed("mariadb")) {
      setupPrompted = true;
      openSetup();
    }
  }

  // Catatan startup hanya tampil sekali, dengan gaya info, dan tidak menimpa
  // pesan aksi yang baru saja muncul.
  //
  // Cacat 0.1.15: catatan dari penyusunan daftar layanan bisa menyebut
  // "is not installed" untuk komponen yang panel dan panduan sebut terpasang.
  // Satu layar tidak boleh memuat dua jawaban. Yang dipakai adalah daftar
  // komponen (berkas programnya ada di disk); catatan yang bertentangan
  // diganti satu kalimat yang menyebut keadaan sebenarnya dan jalan keluarnya.
  const notes = next.notes.map((note) => {
    const cocok = /^(apache|nginx|php|mariadb) is not installed(.*)$/i.exec(note.trim());
    if (!cocok) {
      return note;
    }
    const id = cocok[1].toLowerCase();
    const komponen = next.components.find((item) => item.id === id);
    const versi = komponen?.active ?? komponen?.installed?.[0] ?? "";
    const nama = komponen?.display ?? cocok[1];
    if (komponen && (komponen.installed.length > 0 || komponen.active)) {
      return `${nama} ${versi} is installed, but Larasan has no service for it. Restart Larasan to rebuild the service list.`;
    }
    // Komponen yang tidak ada sama sekali: kalimatnya menyebut apa yang tidak
    // ditemukan di disk dan di mana memperbaikinya, bukan "not installed" yang
    // bisa berdampingan dengan panduan yang menyebut komponen lain terpasang.
    return `${nama} was not found${cocok[2]}. Install it from Components.`;
  });
  if (!next.elevated) {
    notes.push("Not running as Administrator: Windows will refuse changes to the hosts file.");
  }
  const key = notes.join("\n");
  // Catatan startup menunggu kalau banner hasil aksi sedang tampil.
  if (key !== "" && key !== lastNotes) {
    if (bannerHasilAksi) {
      catatanTertunda = key;
    } else {
      lastNotes = key;
      catatanTertunda = "";
      banner(key, "info", "", true);
    }
  }
  syncBannerSpace();
  // C23: panel yang sedang terbuka dibangun ulang dari snapshot ini, jadi
  // perubahan status layanan langsung terlihat tanpa memindahkan fokus.
  segarkanPanelTerbuka();
}

// Satu permintaan snapshot pada satu waktu. Kalau pengguna membuka-tutup
// jendela berkali-kali saat backend sedang sibuk, permintaan yang datang saat
// satu sedang berjalan hanya menandai "perlu sekali lagi": sepuluh permintaan
// tidak boleh menumpuk dan semuanya jalan berurutan sesudahnya.
let snapshotBerjalan = false;
let snapshotPerluUlang = false;

async function refresh(): Promise<void> {
  if (snapshotBerjalan) {
    snapshotPerluUlang = true;
    return;
  }
  snapshotBerjalan = true;
  try {
    do {
      snapshotPerluUlang = false;
      const next = await invoke<Snapshot>("snapshot");
      renderSnapshot(next);
      await loadProfiles();
    } while (snapshotPerluUlang);
  } catch (error) {
    renderFatalError(String(error));
  } finally {
    snapshotBerjalan = false;
  }
}

// ---------------------------------------------------------------- wiring

function wire(): void {
  el("menu-button").addEventListener("click", () => {
    if (menuVisible()) {
      hideMenu();
    } else {
      showMenu();
    }
  });

  document.addEventListener("click", (event) => {
    const target = event.target;
    if (target instanceof Element && (target.closest("#menu") || target.closest("#menu-button"))) {
      return;
    }
    hideMenu();
  });

  // Laragon membuka menu dengan klik kanan di mana saja di jendela. Di dalam
  // kotak isian dan blok teks, menu bawaan (salin/tempel) yang dipakai.
  document.addEventListener("contextmenu", (event) => {
    const target = event.target;
    if (target instanceof Element && target.closest("input, textarea, select, pre, [contenteditable='true']")) {
      return;
    }
    event.preventDefault();
    openMenuAt(event.clientX, event.clientY);
  });

  el("menu").addEventListener("keydown", handleMenuKey);
  el("panel-close").addEventListener("click", closePanel);
  el("banner-close").addEventListener("click", clearBanner);
  el("btn-help").addEventListener("click", openHelp);
  el("btn-question").addEventListener("click", openAbout);
  el("btn-preferences").addEventListener("click", openSettings);

  // Tombol Sync sites di kepala daftar service: menulis ulang vhost dan hosts.
  const syncAll = el<HTMLButtonElement>("btn-sync");
  syncAll.title = "Write the vhost files for every site and update the hosts file";
  syncAll.addEventListener("click", () => {
    void (async () => {
      syncAll.disabled = true;
      try {
        await runSyncSites();
      } finally {
        syncAll.disabled = false;
      }
    })();
  });

  // Jendela tanpa bingkai bawaan: tepi digeser lewat API jendela Tauri.
  // Galat diabaikan karena di peramban tiruan perintah ini tidak ada, dan
  // jendela asli tetap bisa diubah ukurannya dari judul sistem.
  document.querySelectorAll<HTMLElement>(".resize-edge").forEach((tepi) => {
    tepi.addEventListener("pointerdown", (event: PointerEvent) => {
      if (event.button !== 0) {
        return;
      }
      event.preventDefault();
      const arah = tepi.dataset.resize;
      if (!arah) {
        return;
      }
      void invoke("plugin:window|start_resize_dragging", { value: arah }).catch(
        () => undefined,
      );
    });
  });

  // Ikon dan label tombol maximize mengikuti keadaan jendela: sesudah
  // maximize tombolnya menjadi Restore. Keadaan bisa berubah tanpa tombol ini
  // (klik ganda pada bilah judul, tombol restore bawaan Windows), jadi
  // keadaannya ditanyakan ulang setiap kali jendela berubah ukuran.
  function aturTombolMaximize(maximized: boolean): void {
    const tombol = el("win-max");
    tombol.textContent = maximized ? "\u2750" : "\u25A1";
    const label = maximized ? "Restore" : "Maximize";
    tombol.title = label;
    tombol.setAttribute("aria-label", label);
    tombol.dataset.maximized = maximized ? "1" : "0";
  }
  async function segarkanTombolMaximize(): Promise<void> {
    try {
      aturTombolMaximize(await invoke<boolean>("window_state"));
    } catch {
      // Peramban tiruan tidak punya perintah ini; label dibiarkan apa adanya.
    }
  }
  // Bilah judul bisa digeser dengan kursor. Penanda data-tauri-drag-region
  // sudah ada di bilah, ikon, dan teks judul, tetapi pemilik melaporkan
  // jendela tidak bisa dipindahkan di Windows, jadi geser juga diminta
  // eksplisit ke backend. Tombol dan apa pun yang bisa diklik tidak ikut
  // menyeret, dan tetap bekerja sekali klik.
  const bilah = document.querySelector<HTMLElement>(".titlebar");
  const bukanTombol = (target: EventTarget | null) => {
    const node = target as HTMLElement | null;
    return !node?.closest("button, a, input, select, textarea, [role='button'], [role='menuitem']");
  };
  if (bilah) {
    bilah.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 || !bukanTombol(event.target)) {
        return;
      }
      void invoke("window_action", { action: "drag" }).catch(() => undefined);
    });
    // Klik dua kali di area kosong bilah memaksimalkan, dan sekali lagi
    // mengembalikan. "maximize" di backend memang mengubah keadaan, bukan
    // hanya memaksimalkan.
    bilah.addEventListener("dblclick", (event) => {
      if (!bukanTombol(event.target)) {
        return;
      }
      void invoke("window_action", { action: "maximize" })
        .then(async () => {
          await segarkanTombolMaximize();
          window.setTimeout(() => void segarkanTombolMaximize(), 120);
        })
        .catch(() => undefined);
    });
  }
  for (const [id, action] of [
    ["win-min", "minimize"],
    ["win-max", "maximize"],
    ["win-close", "close"],
  ] as Array<[string, string]>) {
    el(id).addEventListener("click", () => {
      void invoke("window_action", { action }).then(async () => {
        if (action === "maximize") {
          // Keadaan jendela tidak langsung berubah sesudah perintah dikirim,
          // jadi ditanyakan dua kali.
          await segarkanTombolMaximize();
          window.setTimeout(() => void segarkanTombolMaximize(), 120);
        }
      }).catch(() => undefined);
    });
  }
  window.addEventListener("resize", () => void segarkanTombolMaximize());
  void segarkanTombolMaximize();
  wireUpdates();

  // Start all / Stop all: dulu tombol di bar bawah, sekarang satu tautan di
  // kepala bagian Services.
  el("btn-toggle").addEventListener("click", async () => {
    const button = el<HTMLButtonElement>("btn-toggle");
    if (button.dataset.busy === "1") {
      return;
    }
    const running = (snapshot?.services ?? []).some((service) => service.running);
    button.dataset.busy = "1";
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    const previous = button.textContent ?? "";
    button.textContent = running ? "Stopping..." : "Starting...";
    try {
      const report = await call<ActionReport>(running ? "stop_all" : "start_all", { urutan: urutanLayanan() });
      banner(
        reportText(report, running ? "stopped" : "started") ||
          (running ? "All services stopped" : "All services were asked to start"),
        report.failed.length ? "error" : "success",
      );
      await refresh();
    } catch {
      // call() sudah menampilkan galatnya di banner.
    } finally {
      button.dataset.busy = "0";
      button.disabled = snapshot === null;
      button.removeAttribute("aria-busy");
      if (button.textContent === "Stopping..." || button.textContent === "Starting...") {
        button.textContent = previous;
      }
      updateSummary();
    }
  });

  // Pencarian situs menyaring daftar tanpa memuat ulang snapshot.
  el("site-search").addEventListener("input", (event) => {
    const target = event.target;
    siteFilter = target instanceof HTMLInputElement ? target.value : "";
    renderSites(snapshot?.sites ?? []);
  });

  el("btn-new-site").addEventListener("click", openNewSite);

  window.addEventListener("resize", () => {
    syncBannerSpace();
    // Menu yang sedang terbuka digeser ulang, bukan ditutup: jendela bisa
    // berubah ukuran tanpa pengguna menyentuh menu.
    if (menuVisible()) {
      const rect = el("menu").getBoundingClientRect();
      placeMenu(rect.left, rect.top);
    }
  });
  if (typeof ResizeObserver !== "undefined") {
    new ResizeObserver(() => syncBannerSpace()).observe(el("banner"));
  }
}

// Backup otomatis: sekali saat aplikasi siap, lalu berkala selama aplikasi
// berjalan. Keputusan "sudah waktunya" ada di backend (backup::perlu_otomatis),
// jadi jadwal yang terlewat karena aplikasi mati dijalankan sekali di sini,
// bukan dikejar berkali-kali.
function startAutomaticBackup(): void {
  const sekali = async (): Promise<void> => {
    try {
      const hasil = await call<string | null>("backup_otomatis");
      if (hasil) {
        banner(`Automatic backup written: ${hasil}`, "success");
        await refresh();
      }
    } catch {
      // call() sudah menampilkan galatnya; kegagalannya juga tercatat di state
      // sehingga panel Database menyebutnya.
    }
  };
  void sekali();
  window.setInterval(() => void sekali(), 15 * 60 * 1000);
}

// Penyegaran ringan: hanya status proses, tanpa rebuild_specs atau is_elevated.
function startStatusPolling(): void {
  window.setInterval(() => {
    void (async () => {
      if (!snapshot) {
        return;
      }
      try {
        const statuses = await invoke<ServiceStatus[]>("service_status");
        if (!snapshot) {
          return;
        }
        const changed =
          statuses.length !== snapshot.services.length ||
          statuses.some((next) => {
            const current = snapshot?.services.find((item) => item.id === next.id);
            return !current || current.running !== next.running || current.pid !== next.pid;
          });
        if (changed) {
          snapshot = { ...snapshot, services: statuses };
          renderServices(statuses);
          // C23: layanan yang mati di belakang panel yang sedang terbuka harus
          // terlihat di panel itu, bukan hanya di daftar layanan.
          segarkanPanelTerbuka();
        }
      } catch {
        // Jendela sedang ditutup atau backend sibuk; coba lagi pada putaran berikut.
      }
    })();
  }, 3000);
}

/// Salinan Larasan lain yang memakai folder data yang sama. Jendela ini hanya
/// memberi tahu, tidak menyentuh apa pun, jadi pemeriksaannya ada di jalur
/// pembukaan sebelum snapshot dimuat: kalau ditaruh di penangan tombol, kartunya
/// tidak pernah tampil untuk orang yang baru membuka Larasan kedua kali.
let konflikInstance = false;

async function periksaKonflikInstance(): Promise<boolean> {
  try {
    const konflik = await invoke<{ pid: number; exe: string | null; data: string | null } | null>(
      "instance_conflict",
    );
    if (!konflik) {
      return false;
    }
    konflikInstance = true;
    renderKonflikInstance(konflik);
    return true;
  } catch {
    // Build lama tanpa perintah ini: tidak ada konflik yang bisa dilaporkan.
    return false;
  }
}

// C23: jendela kembali fokus = kesempatan menyegarkan panel yang terbuka.
window.addEventListener("focus", () => {
  // C23: keadaan dibaca ulang lebih dulu; renderSnapshot yang membangun ulang
  // panel yang sedang terbuka.
  //
  // Tidak di layar konflik dan layar galat: di sana tidak ada daftar layanan
  // yang perlu disegarkan, dan refresh yang gagal justru mengganti kartunya
  // dengan kartu galat lain, termasuk tombol yang baru saja diklik pengguna.
  if (snapshot === null || konflikInstance) {
    return;
  }
  void refresh().catch(() => undefined);
});

window.addEventListener("DOMContentLoaded", () => {
  wire();
  pasangPintasanZoom();
  syncBannerSpace();
  void (async () => {
    if (await periksaKonflikInstance()) {
      return;
    }
    await refresh();
  })();
  startStatusPolling();
  startAutomaticBackup();
});

// ---------------------------------------------------------------- pembaruan

type UpdateInfo = {
  available: boolean;
  current_version: string;
  version: string | null;
  notes: string | null;
};

// Pemeriksaan dan unduhan berjalan di Rust. UI hanya membaca tahap terakhir
// yang dilaporkan `update_status`.
type UpdateStatus = {
  stage: string;
  version: string | null;
  notes: string | null;
  downloaded: number;
  total: number | null;
  error: string | null;
  ready: boolean;
  /** Apa yang menahan pemasangan sekarang, kalau ada. */
  hold: string | null;
};

// Pemeriksaan berjalan tiap beberapa jam di latar belakang, jadi jendela hanya
// perlu sesekali menanyakan hasilnya.
const UPDATE_NOTICE_POLL_MS = 20000;

function wireUpdates(): void {
  const button = el<HTMLButtonElement>("btn-update");
  const popover = el<HTMLDivElement>("update-popover");
  const status = el<HTMLParagraphElement>("update-status");
  const bar = el<HTMLProgressElement>("update-bar");
  const checkButton = el<HTMLButtonElement>("update-check");
  const downloadButton = el<HTMLButtonElement>("update-download");
  const restartButton = el<HTMLButtonElement>("update-restart");
  let timer = 0;
  // Versi yang pemberitahuannya sudah tampil, supaya banner tidak berulang.
  let announced: string | null = null;
  let action: "download" | null = null;

  const stopPolling = (): void => {
    if (timer !== 0) {
      window.clearInterval(timer);
      timer = 0;
    }
  };

  // Tidak ada tombol pasang: pemasangan berjalan sendiri. Yang tersisa hanya
  // tombol unduh untuk memulai lebih awal.
  const setAction = (next: "download" | null): void => {
    action = next;
    downloadButton.hidden = next === null;
    downloadButton.textContent = "Download now";
    downloadButton.title = "Download the update now instead of waiting for the background check.";
  };

  const close = (): void => {
    stopPolling();
    popover.classList.add("hidden");
  };

  const place = (): void => {
    const rect = button.getBoundingClientRect();
    popover.style.top = `${Math.round(rect.bottom + 6)}px`;
    popover.style.right = `${Math.round(window.innerWidth - rect.right)}px`;
  };

  const open = (): void => {
    place();
    popover.classList.remove("hidden");
    button.classList.add("active");
    void refresh();
  };

  const describe = (next: UpdateStatus): string => {
    if (next.stage === "blocked") {
      return next.hold ?? "The last update could not be installed. The next release installs automatically.";
    }
    if (next.stage === "installing") {
      return `Installing ${next.version ?? "the update"}. Larasan closes while the installer runs and opens again when it finishes.`;
    }
    if (next.ready) {
      const siap = `Version ${next.version ?? "?"} is downloaded.`;
      return next.hold === null ? `${siap} It installs automatically.` : `${siap} ${next.hold}`;
    }
    switch (next.stage) {
      case "checking":
        return "Checking for updates...";
      case "downloading": {
        if (next.total !== null && next.total > 0) {
          const percent = Math.round((next.downloaded / next.total) * 100);
          return `Downloading the update: ${percent}%`;
        }
        return `Downloading the update: ${Math.round(next.downloaded / 1048576)} MB`;
      }
      case "installing":
        return "Installing the update...";
      case "installed":
        return "Update installed. Restart Larasan to finish. The installer closes Larasan while it runs.";
      case "failed":
        return `Update failed: ${next.error ?? "unknown error"}`;
      case "uptodate":
        return "You are on the latest version.";
      default:
        return "Press Check for updates to ask GitHub for the newest release.";
    }
  };

  // Penolakan pemasangan (mis. service masih berjalan) harus BERTAHAN: refresh
  // menggambar ulang status dari keadaan yang masih "ready", dan dulu kalimat
  // penolakan tertimpa dalam hitungan milidetik sehingga tombolnya terasa
  // tidak melakukan apa pun.
  let penolakan: string | null = null;

  const render = (next: UpdateStatus): void => {
    status.textContent = penolakan ?? describe(next);
    bar.hidden = next.stage !== "downloading";
    bar.value =
      next.total !== null && next.total > 0
        ? Math.round((next.downloaded / next.total) * 100)
        : 0;
    restartButton.hidden = next.stage !== "installed";
    if (next.ready) {
      setAction(null);
      const versi = next.version ?? "";
      button.title =
        next.hold === null
          ? `Update ${versi} installs automatically`.trim()
          : `Update ${versi} waits: ${next.hold}`;
    } else if (next.stage === "failed") {
      // Unduhan sebelumnya dibuang, jadi satu-satunya jalan adalah mengunduh
      // ulang.
      setAction("download");
    } else {
      setAction(null);
    }
  };

  const readStatus = async (): Promise<UpdateStatus | null> => {
    try {
      return await invoke<UpdateStatus>("update_status");
    } catch {
      return null;
    }
  };

  async function refresh(): Promise<void> {
    const next = await readStatus();
    if (next) {
      render(next);
      return;
    }
    // Status tidak terbaca: katakan itu. Panel yang diam membuat pengguna tidak
    // bisa membedakan "tidak ada pembaruan" dari "tidak tahu".
    status.textContent =
      "Update status could not be read, so it is unknown right now. Press Check for updates to ask GitHub again.";
    bar.hidden = true;
    setAction(null);
  }

  // Pemberitahuan bahwa unduhan sudah siap, tanpa membuka popover.
  async function announce(): Promise<void> {
    const next = await readStatus();
    if (!next || !next.ready || next.version === null || announced === next.version) {
      return;
    }
    announced = next.version;
    button.title = `Update ${next.version} installs automatically`;
    banner(
      next.hold === null
        ? `Larasan ${next.version} is downloaded and installs automatically.`
        : `Larasan ${next.version} is downloaded and installs as soon as ${next.hold.replace(/^The update installs as soon as /, "")}`,
      "success",
    );
  }

  button.addEventListener("click", (event) => {
    event.stopPropagation();
    if (popover.classList.contains("hidden")) {
      open();
    } else {
      close();
      button.classList.remove("active");
    }
  });

  const hideAll = (): void => {
    close();
    button.classList.remove("active");
  };

  el("update-close").addEventListener("click", hideAll);

  popover.addEventListener("pointerdown", (event) => {
    event.stopPropagation();
  });

  document.addEventListener("pointerdown", (event) => {
    const target = event.target as Node | null;
    if (popover.classList.contains("hidden")) {
      return;
    }
    if (target !== null && (popover.contains(target) || button.contains(target))) {
      return;
    }
    hideAll();
  });

  document.addEventListener("keydown", (event) => {
    // Escape selalu menutup menu yang masih tergambar, juga saat fokus sudah
    // berpindah keluar dari menu: keadaan "menu terbuka tanpa fokus di
    // dalamnya" tidak boleh bertahan.
    if (event.key === "Escape" && menuVisible()) {
      hideMenu();
      el("menu-button").focus();
      event.preventDefault();
      return;
    }
    // Panel non-modal ditutup dengan Escape, dan fokus kembali ke pembukanya.
    if (event.key === "Escape" && panelIsOpen()) {
      closePanel();
      event.preventDefault();
      return;
    }
    if (event.key === "Escape" && !popover.classList.contains("hidden")) {
      hideAll();
    }
  });

  checkButton.addEventListener("click", () => {
    void (async () => {
      stopPolling();
      setAction(null);
      restartButton.hidden = true;
      bar.hidden = true;
      status.textContent = "Checking...";
      try {
        const info = await invoke<UpdateInfo>("check_update");
        if (!info.available) {
          status.textContent = `You are on the latest version (${info.current_version}).`;
          return;
        }
        const notes = info.notes ? ` ${info.notes}` : "";
        status.textContent = `Version ${info.version ?? "?"} is available. You are on ${info.current_version}.${notes}`;
        setAction("download");
      } catch (error) {
        status.textContent = `Could not check for updates: ${String(error)}`;
      }
    })();
  });

  downloadButton.addEventListener("click", () => {
    void (async () => {
      if (action === null) {
        return;
      }
      downloadButton.hidden = true;
      restartButton.hidden = true;
      bar.hidden = false;
      bar.value = 0;
      status.textContent = "Downloading the update...";
      stopPolling();
      timer = window.setInterval(() => void refresh(), 500);
      try {
        await invoke("download_update");
      } catch (error) {
        stopPolling();
        bar.hidden = true;
        status.textContent = `Could not download the update: ${String(error)}`;
        setAction("download");
        return;
      }
      stopPolling();
      await refresh();
    })();
  });

  restartButton.addEventListener("click", () => {
    void (async () => {
      status.textContent = "Restarting...";
      try {
        await invoke("restart_app");
      } catch (error) {
        status.textContent = `Could not restart: ${String(error)}`;
      }
    })();
  });

  // Pemasangan pembaruan menutup proses, jadi isian yang belum dikirim harus
  // diketahui Rust sebelum pemasangan dijalankan. Isian Larasan hidup di
  // dialog: dialog yang terbuka dan berisi teks dianggap belum disimpan.
  const adaIsianBelumSimpan = (): boolean => {
    const dialog = document.getElementById("dialog");
    if (!(dialog instanceof HTMLDialogElement) || !dialog.open) {
      return false;
    }
    for (const field of dialog.querySelectorAll("input, textarea, select")) {
      if (
        field instanceof HTMLInputElement &&
        (field.type === "checkbox" || field.type === "radio" || field.type === "button")
      ) {
        continue;
      }
      if ((field as HTMLInputElement).value.trim() !== "") {
        return true;
      }
    }
    return false;
  };

  const laporkanIsian = (): void => {
    void invoke("set_unsaved_input", { ada: adaIsianBelumSimpan() }).catch(() => {
      // Backend tanpa perintah ini bukan alasan untuk mengganggu pengguna.
    });
  };
  window.setInterval(laporkanIsian, 2000);
  laporkanIsian();

  window.setInterval(() => void announce(), UPDATE_NOTICE_POLL_MS);
  window.setTimeout(() => void announce(), 12000);
}

// ---------------------------------------------------------------- penyiapan

type SetupItem = {
  id: string;
  display: string;
  version: string;
  url: string;
  checksum: string;
  checksum_source: string;
};

type SetupPlan = {
  missing: string[];
  /** Komponen yang folder versinya ada tetapi programnya tidak ditemukan. */
  tanpa_program?: string[];
  items: SetupItem[];
  system_php: string | null;
  error: string | null;
};

type SetupProgress = {
  running: boolean;
  component: string;
  stage: string;
  downloaded: number;
  total: number | null;
  finished: string[];
  error: string | null;
};

// Keadaan penyiapan hidup di luar panel: menutup panel tidak menghentikan
// unduhan, dan membukanya lagi menampilkan progres yang sedang berjalan.
type SetupUi = {
  running: boolean;
  status: string;
  barValue: number;
  barVisible: boolean;
};

let setupUi: SetupUi = { running: false, status: "", barValue: 0, barVisible: false };
let setupTimer = 0;
let setupRender: (() => void) | null = null;

function stopSetupPolling(): void {
  if (setupTimer !== 0) {
    window.clearInterval(setupTimer);
    setupTimer = 0;
  }
}

function applySetupProgress(progress: SetupProgress): void {
  if (progress.error !== null) {
    setupUi.running = false;
    setupUi.barVisible = false;
    setupUi.status = `Setup failed: ${progress.error}`;
    stopSetupPolling();
  } else if (!progress.running && progress.stage === "done") {
    setupUi.running = false;
    setupUi.barValue = 100;
    setupUi.barVisible = true;
    setupUi.status = `Done: ${progress.finished.join(", ")}. Press Start to run the services.`;
    stopSetupPolling();
    void refresh();
  } else if (progress.total !== null && progress.total > 0) {
    const percent = Math.round((progress.downloaded / progress.total) * 100);
    setupUi.barValue = percent;
    setupUi.barVisible = true;
    setupUi.status = `${progress.component}: ${progress.stage} ${percent}% (${megabytes(progress.downloaded)} of ${megabytes(progress.total)})`;
  } else if (progress.downloaded > 0) {
    setupUi.barVisible = true;
    setupUi.status = `${progress.component}: ${progress.stage} ${megabytes(progress.downloaded)}`;
  } else if (progress.component !== "") {
    setupUi.status = `${progress.component}: ${progress.stage}`;
  }
  setupRender?.();
}

function startSetupPolling(): void {
  stopSetupPolling();
  setupTimer = window.setInterval(() => {
    void (async () => {
      try {
        applySetupProgress(await invoke<SetupProgress>("setup_progress"));
      } catch (error) {
        setupUi.running = false;
        setupUi.status = `Could not read setup progress: ${String(error)}`;
        stopSetupPolling();
        setupRender?.();
      }
    })();
  }, 500);
}

function openSetup(): void {
  openPanel("Set up components", (body) => {
    const box = document.createElement("div");
    box.className = "grid full";
    const intro = document.createElement("p");
    intro.className = "full panel-note";
    intro.textContent =
      "Larasan does not ship Apache, PHP or MariaDB. This panel downloads the newest official Windows build of each one, checks the SHA256 published by the vendor, and unpacks it into the portable folder.";
    const list = document.createElement("div");
    list.className = "full setup-list";
    const status = document.createElement("p");
    status.className = "full panel-status";
    const bar = document.createElement("progress");
    bar.className = "full";
    bar.max = 100;
    bar.value = 0;
    bar.hidden = true;
    const row = document.createElement("div");
    row.className = "full setup-actions";
    const installAll = document.createElement("button");
    installAll.className = "link-btn";
    installAll.textContent = "Install all";
    installAll.hidden = true;
    const useSystem = document.createElement("button");
    useSystem.className = "link-btn";
    useSystem.textContent = "Use the PHP already on this PC";
    useSystem.hidden = true;
    const hide = document.createElement("button");
    hide.className = "link-btn";
    hide.textContent = "Close panel";
    hide.addEventListener("click", closePanel);
    row.append(installAll, useSystem, hide);
    box.append(intro, list, status, bar, row);
    body.appendChild(box);

    let plan: SetupPlan | null = null;

    const renderUi = (): void => {
      status.textContent = setupUi.status;
      bar.hidden = !setupUi.barVisible;
      bar.value = setupUi.barValue;
      if (plan) {
        installAll.hidden = setupUi.running || plan.missing.length === 0;
        installAll.disabled = setupUi.running;
      }
      if (setupUi.running) {
        status.textContent = `${setupUi.status} Closing this panel does not stop the download.`;
      }
    };

    setupRender = renderUi;

    const renderPlan = (next: SetupPlan): void => {
      plan = next;
      list.innerHTML = "";
      if (next.error !== null) {
        setupUi.status = `Could not read the vendor manifests: ${next.error}`;
        renderUi();
        return;
      }
      if (next.items.length === 0) {
        setupUi.status = "No components to install.";
        renderUi();
        return;
      }
      for (const item of next.items) {
        const line = document.createElement("div");
        line.className = "setup-row";
        const name = document.createElement("span");
        name.className = "setup-name";
        name.textContent = `${item.display} ${item.version}`;
        const state = document.createElement("span");
        state.className = "setup-state";
        state.textContent = next.missing.includes(item.id)
          ? (next.tanpa_program ?? []).includes(item.id)
            ? "version folder present, program not found"
            : "not installed"
          : "installed";
        line.append(name, state);
        list.appendChild(line);
      }
      setupUi.status =
        next.missing.length === 0
          ? "Every component is installed. Press Start when you are ready."
          : `${next.missing.length} component(s) still missing. The download runs from the vendor's own server.`;
      useSystem.hidden = next.system_php === null;
      if (next.system_php !== null) {
        useSystem.textContent = `Use the PHP at ${next.system_php}`;
      }
      renderUi();
    };

    installAll.addEventListener("click", () => {
      void (async () => {
        setupUi.running = true;
        setupUi.barVisible = true;
        setupUi.barValue = 0;
        setupUi.status = "Starting the download...";
        renderUi();
        startSetupPolling();
        try {
          await invoke("setup_start", { ids: [] });
        } catch (error) {
          setupUi.running = false;
          setupUi.barVisible = false;
          setupUi.status = `Setup failed: ${String(error)}`;
          stopSetupPolling();
          renderUi();
        }
      })();
    });

    useSystem.addEventListener("click", () => {
      void (async () => {
        try {
          const next = await invoke<SetupPlan>("setup_plan");
          if (next.system_php === null) {
            return;
          }
          await invoke("setup_use_system_php", { path: next.system_php });
          setupUi.status = `PHP from ${next.system_php} will be used. Apache and MariaDB still need to be installed.`;
          renderUi();
          await refresh();
        } catch (error) {
          setupUi.status = `Could not use the system PHP: ${String(error)}`;
          renderUi();
        }
      })();
    });

    renderUi();
    if (setupUi.running) {
      startSetupPolling();
    }
    void (async () => {
      try {
        renderPlan(await invoke<SetupPlan>("setup_plan"));
      } catch (error) {
        setupUi.status = `Could not read the vendor manifests: ${String(error)}`;
        renderUi();
      }
    })();
  });
}

// ---------------------------------------------------------------- komponen

type ComponentTemplate = {
  id: string;
  display: string;
  homepage: string;
  url_template: string;
  checksum_url_template: string | null;
  notes: string;
};

function versionError(raw: string): string | null {
  const text = raw.trim();
  if (text === "") {
    return "Enter a version such as 8.3.14.";
  }
  if (!/^\d+(\.\d+)*$/.test(text)) {
    return "Use digits and dots only, such as 8.3.14.";
  }
  return null;
}

function checksumError(
  raw: string,
  required: boolean,
  emptyMessage = "Paste the SHA256 you trust; this vendor publishes none.",
): string | null {
  const text = raw.trim();
  if (text === "") {
    return required ? emptyMessage : null;
  }
  if (!/^[A-Fa-f0-9]{64}$/.test(text)) {
    return "A SHA256 is 64 hexadecimal characters.";
  }
  return null;
}

function openComponents(): void {
  openPanel("Components", (body) => {
    const box = document.createElement("div");
    box.className = "grid full";
    const note = document.createElement("p");
    note.className = "full panel-note";
    note.textContent =
      "Larasan does not ship these binaries. Each row installs the version you type from the vendor's own site and checks the SHA256 you provide.";
    const status = document.createElement("p");
    status.className = "full panel-status";
    status.textContent = "Reading the component catalog...";
    const list = document.createElement("div");
    list.className = "full setup-list";
    box.append(note, status, list);
    body.appendChild(box);

    const renderRows = (templates: ComponentTemplate[]): void => {
      list.innerHTML = "";
      for (const template of templates) {
        const view = snapshot?.components.find((item) => item.id === template.id);
        const versions = view?.installed ?? [];

        const row = document.createElement("div");
        row.className = "setup-row setup-row-block";

        const head = document.createElement("div");
        head.className = "setup-row-head";
        const name = document.createElement("span");
        name.className = "setup-name";
        name.textContent = versions.length
          ? `${template.display} — ${versions.map((versi) => portLabel(view, versi)).join(", ")}`
          : template.display;

        const controls = document.createElement("span");
        controls.className = "setup-actions";

        const versionInput = document.createElement("input");
        versionInput.placeholder = "version";
        versionInput.title = `Version of ${template.display} to install or repair`;
        versionInput.setAttribute("aria-label", `Version for ${template.display}`);
        // Versi yang sudah terpasang diisi lebih dulu: pengguna yang menekan
        // Repair tidak perlu mengetik ulang versinya.
        if (view?.active) {
          versionInput.value = view.active;
        }

        const checksumInput = document.createElement("input");
        checksumInput.placeholder = "sha256";
        checksumInput.title = template.checksum_url_template
          ? "Leave empty to read the SHA256 from the vendor's checksum file."
          : "This vendor publishes no checksum file, so paste the SHA256 you trust.";
        checksumInput.setAttribute("aria-label", `SHA256 for ${template.display}`);
        // Checksum untuk versi terpasang sudah diketahui aplikasi (dicatat saat
        // dipasang, atau ditanam di aplikasi), jadi kolomnya diisi lebih dulu:
        // Repair jadi satu klik, bukan menyalin hash dari halaman vendor.
        if (view?.repair_checksum) {
          checksumInput.value = view.repair_checksum;
        }

        const install = document.createElement("button");
        install.className = "link-btn";
        install.textContent = "Install";

        const hint = document.createElement("span");
        hint.className = "field-error";
        hint.setAttribute("role", "alert");

        const checksumRequired = template.checksum_url_template === null;
        // Pesan validasi baru muncul setelah baris disentuh, supaya panel tidak
        // langsung penuh galat saat dibuka.
        let touched = false;

        const validate = (): boolean => {
          const problems: string[] = [];
          const versionMessage = versionError(versionInput.value);
          if (versionMessage !== null) {
            problems.push(versionMessage);
          }
          const sumMessage = checksumError(checksumInput.value, checksumRequired);
          if (sumMessage !== null) {
            problems.push(sumMessage);
          }
          hint.textContent = touched ? problems.join(" ") : "";
          if (problems.length) {
            install.disabled = true;
            install.title = "Fill in the version and checksum first";
          } else {
            install.disabled = false;
            install.title = `Install ${template.display} ${versionInput.value.trim()}`;
          }
          return problems.length === 0;
        };
        versionInput.addEventListener("input", () => {
          touched = true;
          validate();
        });
        checksumInput.addEventListener("input", () => {
          touched = true;
          validate();
        });
        validate();

        install.addEventListener("click", () => {
          void (async () => {
            touched = true;
            if (!validate()) {
              return;
            }
            install.disabled = true;
            install.textContent = "Installing...";
            const version = versionInput.value.trim();
            status.textContent = `Installing ${template.display} ${version}...`;
            try {
              await invoke("install_component", {
                id: template.id,
                version,
                checksum: checksumInput.value.trim() || null,
              });
              // Pesan sukses bertahan: refresh() dan renderRows() tidak
              // menyentuh baris status ini.
              status.textContent = `${template.display} ${version} installed.`;
              await refresh();
              renderRows(templates);
            } catch (error) {
              status.textContent = `Could not install ${template.display}: ${String(error)}`;
              install.textContent = "Install";
              validate();
            }
          })();
        });

        const repair = document.createElement("button");
        repair.className = "link-btn";
        repair.textContent = "Repair";
        // Peringatan sebelum mulai: Repair mengganti seluruh folder versi, jadi
        // modul tambahan atau conf yang diedit di dalamnya ikut hilang.
        repair.title =
          `Reinstall ${template.display} into its version folder. That folder is replaced: ` +
          "module files you added there, or configs you edited inside it, are lost.";
        repair.title = `Reinstall ${template.display}: deletes that version's folder and installs the same version again`;
        repair.addEventListener("click", () => {
          void (async () => {
            touched = true;
            // Repair hanya butuh versi. Checksum boleh kosong: backend memakai
            // checksum yang dicatat saat dipasang atau yang ditanam di
            // aplikasi, dan menolak kalau tidak ada keduanya.
            const version = versionInput.value.trim();
            if (version === "") {
              hint.textContent = "Fill in the version to repair first.";
              return;
            }
            repair.disabled = true;
            repair.textContent = "Repairing...";
            try {
              // Checksum kosong berarti "tidak diisi", bukan string kosong:
              // backend membandingkan dengan string kosong dan melaporkan
              // ChecksumMismatch yang menyesatkan.
              const checksum = checksumInput.value.trim();
              // Backend mengembalikan kalimat hasilnya: bisa "dipasang ulang",
              // bisa juga "sudah lengkap, tidak ada yang dipasang ulang".
              const pesan = await invoke<string>("repair_component", {
                id: template.id,
                version,
                checksum: checksum === "" ? null : checksum,
              });
              status.textContent = pesan;
              await refresh();
              renderRows(templates);
            } catch (error) {
              status.textContent = `Could not repair ${template.display}: ${String(error)}`;
              repair.textContent = "Repair";
              repair.disabled = false;
            }
          })();
        });
        controls.append(versionInput, checksumInput, install, repair);

        // Node, Python, dan Composer: versi yang bisa dipasang dibaca dari
        // indeks resmi vendor, supaya pengguna tidak perlu mengetik nomor versi
        // dari ingatan. Memilih satu versi hanya mengisi kolom; pemasangannya
        // tetap lewat tombol Install yang sama.
        const indeksVendor: Record<string, { sumber: string; pesan: string; perintah: string }> = {
          node: {
            sumber: "nodejs.org",
            pesan: "Fill in the checksum, then press Install.",
            perintah: "runtime_versions",
          },
          python: {
            sumber: "python.org",
            pesan: "Fill in the checksum, then press Install.",
            perintah: "runtime_versions",
          },
          composer: {
            sumber: "getcomposer.org",
            pesan: "getcomposer.org publishes the SHA256 next to the phar, so leave the checksum field empty.",
            perintah: "composer_versions",
          },
          phpmyadmin: {
            sumber: "phpmyadmin.net",
            pesan: "phpmyadmin.net publishes the SHA256 next to the zip, so leave the checksum field empty. After installing, open it from the Database panel.",
            perintah: "phpmyadmin_versions",
          },
        };
        const indeks = indeksVendor[template.id];
        let runtimeList: HTMLDivElement | null = null;
        if (indeks) {
          const daftar = document.createElement("button");
          daftar.className = "link-btn";
          daftar.textContent = "Available versions";
          daftar.title = `Read the version list from ${indeks.sumber}`;
          const list = document.createElement("div");
          list.className = "runtime-versions";
          list.hidden = true;
          runtimeList = list;
          daftar.addEventListener("click", () => {
            void (async () => {
              daftar.disabled = true;
              try {
                // Perintah Node/Python butuh id, perintah Composer/phpMyAdmin
                // tidak: argumen yang tidak dipakai tidak dikirim, supaya
                // tidak bergantung pada perintah yang mau mengabaikannya.
                const args = indeks.perintah === "runtime_versions" ? { id: template.id } : {};
                const versi = await call<RuntimeVersion[]>(indeks.perintah, args);
                list.innerHTML = "";
                for (const satu of versi.slice(0, 12)) {
                  const pilih = document.createElement("button");
                  pilih.className = "link-btn runtime-version";
                  pilih.textContent = satu.versi;
                  pilih.title = satu.catatan ?? `Use ${template.display} ${satu.versi}`;
                  pilih.addEventListener("click", () => {
                    versionInput.value = satu.versi;
                    versionInput.dispatchEvent(new Event("input", { bubbles: true }));
                    list.hidden = true;
                    status.textContent = `${template.display} ${satu.versi} selected. ${
                      satu.catatan === null || satu.catatan === undefined
                        ? indeks.pesan
                        : `${satu.catatan} ${indeks.pesan}`
                    }`;
                  });
                  list.appendChild(pilih);
                }
                list.hidden = versi.length === 0;
                if (versi.length === 0) {
                  status.textContent = `The vendor published no installable version for ${template.display}.`;
                }
              } catch {
                status.textContent = `Could not read the version list for ${template.display}.`;
              } finally {
                daftar.disabled = false;
              }
            })();
          });
          controls.append(daftar);
        }

        if (versions.length > 1) {
          const active = document.createElement("select");
          active.setAttribute("aria-label", `Active version of ${template.display}`);
          for (const version of versions) {
            const option = document.createElement("option");
            option.value = version;
            option.textContent = version;
            active.appendChild(option);
          }
          active.value = view?.active ?? versions[0];
          active.addEventListener("change", () => {
            void (async () => {
              try {
                await call("switch_version", { id: template.id, version: active.value });
                status.textContent = `${template.display} now uses ${active.value}.`;
                await refresh();
              } catch {
                status.textContent = `Could not switch ${template.display} to ${active.value}.`;
              }
            })();
          });
          controls.append(active);
        }

        head.append(name, controls);
        row.append(head, hint);
        if (runtimeList !== null) {
          row.appendChild(runtimeList);
        }
        list.appendChild(row);
      }
    };

    void (async () => {
      try {
        const templates = await invoke<ComponentTemplate[]>("catalog_templates");
        status.textContent = "";
        renderRows(templates);
      } catch (error) {
        status.textContent = `Could not read the catalog: ${String(error)}`;
      }
    })();
  }, true);
}
