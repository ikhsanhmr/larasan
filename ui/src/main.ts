// UI Larasan: tanpa framework, hanya DOM API dan pemanggilan command Tauri.

import { invoke } from "@tauri-apps/api/core";

type ServiceStatus = {
  id: string;
  display: string;
  running: boolean;
  pid: number | null;
  ports: number[];
  uptime_secs: number | null;
  detail: string;
};

type SiteView = {
  name: string;
  url: string;
  root: string;
  paused: boolean;
  tls: boolean;
  php: boolean;
};

type ComponentView = {
  id: string;
  display: string;
  installed: string[];
  active: string | null;
};

type Settings = {
  tld: string;
  http_port: number;
  https_port: number;
  mysql_port: number;
  postgres_port: number;
  php_fastcgi_port: number;
  web_server: string;
  hosts_path: string | null;
  backup_keep: number;
  autostart_on_launch: boolean;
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
};

type ActionReport = {
  started: string[];
  failed: string[];
  skipped: string[];
  notes: string[];
};

type SyncReport = {
  sites: SiteView[];
  hosts_changed: boolean;
  files_written: number;
  skipped_folders: string[];
};

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) {
    throw new Error(`elemen ${id} tidak ditemukan`);
  }
  return node as T;
}

function banner(message: string, kind: "error" | "info" = "error"): void {
  const node = el<HTMLParagraphElement>("banner");
  if (!message) {
    node.hidden = true;
    node.textContent = "";
    return;
  }
  node.hidden = false;
  node.className = kind === "info" ? "banner info" : "banner";
  node.textContent = message;
}

async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    banner(String(error));
    throw error;
  }
}

function button(label: string, onClick: () => void, extraClass = ""): HTMLButtonElement {
  const node = document.createElement("button");
  node.textContent = label;
  if (extraClass) {
    node.className = extraClass;
  }
  node.addEventListener("click", onClick);
  return node;
}

function renderServices(services: ServiceStatus[]): void {
  const body = el<HTMLTableSectionElement>("service-rows");
  body.innerHTML = "";
  let running = 0;
  for (const service of services) {
    if (service.running) {
      running += 1;
    }
    const row = document.createElement("tr");

    const name = document.createElement("td");
    name.textContent = service.display;
    row.appendChild(name);

    const status = document.createElement("td");
    const pill = document.createElement("span");
    pill.className = service.running ? "pill on" : "pill off";
    pill.textContent = service.running ? "jalan" : "berhenti";
    status.appendChild(pill);
    row.appendChild(status);

    const pid = document.createElement("td");
    pid.textContent = service.pid ? String(service.pid) : "-";
    row.appendChild(pid);

    const ports = document.createElement("td");
    ports.textContent = service.ports.join(", ") || "-";
    row.appendChild(ports);

    const actions = document.createElement("td");
    actions.appendChild(button("Start", async () => {
      await call("start_service", { id: service.id });
      await refresh();
    }));
    actions.appendChild(button("Stop", async () => {
      await call("stop_service", { id: service.id });
      await refresh();
    }));
    actions.appendChild(button("Log", async () => {
      el<HTMLSelectElement>("log-select").value = service.id;
      await loadLog();
    }));
    row.appendChild(actions);

    body.appendChild(row);
  }
  el("service-summary").textContent = `${running} dari ${services.length} service berjalan`;
}

function renderSites(sites: SiteView[]): void {
  const body = el<HTMLTableSectionElement>("site-rows");
  body.innerHTML = "";
  for (const site of sites) {
    const row = document.createElement("tr");

    const name = document.createElement("td");
    name.textContent = site.name + (site.paused ? " (dijeda)" : "");
    row.appendChild(name);

    const url = document.createElement("td");
    const link = document.createElement("a");
    link.textContent = site.url;
    link.href = "#";
    link.addEventListener("click", (event) => {
      event.preventDefault();
      void call("open_url", { url: site.url });
    });
    url.appendChild(link);
    row.appendChild(url);

    const root = document.createElement("td");
    root.className = "path";
    root.textContent = site.root;
    row.appendChild(root);

    const actions = document.createElement("td");
    actions.appendChild(button(site.paused ? "Aktifkan" : "Jeda", async () => {
      await call("set_site_paused", { name: site.name, paused: !site.paused });
      await refresh();
    }));
    actions.appendChild(button("SSL", async () => {
      await call("make_cert", { name: site.name });
      await refresh();
    }));
    row.appendChild(actions);

    body.appendChild(row);
  }
  el("site-summary").textContent = `${sites.length} folder di www`;
}

function renderComponents(components: ComponentView[]): void {
  const body = el<HTMLTableSectionElement>("component-rows");
  body.innerHTML = "";
  for (const component of components) {
    const row = document.createElement("tr");

    const name = document.createElement("td");
    name.textContent = component.display;
    row.appendChild(name);

    const installed = document.createElement("td");
    installed.textContent = component.installed.join(", ") || "belum ada";
    row.appendChild(installed);

    const active = document.createElement("td");
    active.textContent = component.active ?? "-";
    row.appendChild(active);

    const actions = document.createElement("td");
    actions.appendChild(button("Pasang", () => installDialog(component)));
    if (component.installed.length > 1) {
      actions.appendChild(button("Ganti versi", () => switchDialog(component)));
    }
    row.appendChild(actions);

    body.appendChild(row);
  }
}

function field(labelText: string, value = "", type = "text"): { wrap: HTMLLabelElement; input: HTMLInputElement } {
  const wrap = document.createElement("label");
  wrap.textContent = labelText;
  const input = document.createElement("input");
  input.type = type;
  input.value = value;
  wrap.appendChild(input);
  return { wrap, input };
}

async function dialog(title: string, body: HTMLElement[]): Promise<boolean> {
  const node = el<HTMLDialogElement>("dialog");
  el("dialog-title").textContent = title;
  const container = el("dialog-body");
  container.innerHTML = "";
  for (const item of body) {
    container.appendChild(item);
  }
  return new Promise((resolve) => {
    node.addEventListener("close", () => resolve(node.returnValue === "ok"), { once: true });
    node.showModal();
  });
}

async function installDialog(component: ComponentView): Promise<void> {
  const version = field("Versi (tanpa huruf v)", "");
  const checksum = field("Checksum SHA-256 (kosongkan kalau vendor menyediakan berkas checksum)", "");
  const ok = await dialog(`Pasang ${component.display}`, [version.wrap, checksum.wrap]);
  if (!ok) {
    return;
  }
  banner("Mengunduh dan memeriksa checksum...", "info");
  const report = await call<{ version: string; files: number; dir: string }>("install_component", {
    id: component.id,
    version: version.input.value.trim(),
    checksum: checksum.input.value.trim() || null,
  });
  banner(`${component.display} ${report.version} terpasang (${report.files} berkas) di ${report.dir}`, "info");
  await refresh();
}

async function switchDialog(component: ComponentView): Promise<void> {
  const select = document.createElement("select");
  for (const version of component.installed) {
    const option = document.createElement("option");
    option.value = version;
    option.textContent = version;
    if (version === component.active) {
      option.selected = true;
    }
    select.appendChild(option);
  }
  const wrap = document.createElement("label");
  wrap.textContent = "Versi aktif";
  wrap.appendChild(select);
  const ok = await dialog(`Ganti versi ${component.display}`, [wrap]);
  if (!ok) {
    return;
  }
  await call("switch_version", { id: component.id, version: select.value });
  await refresh();
}

async function quickAppDialog(): Promise<void> {
  const kind = document.createElement("select");
  for (const [value, label] of [
    ["blank", "Proyek kosong (index.php)"],
    ["laravel", "Laravel (butuh Composer + internet)"],
    ["wordpress", "WordPress (butuh internet + checksum)"],
  ]) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = label;
    kind.appendChild(option);
  }
  const kindWrap = document.createElement("label");
  kindWrap.textContent = "Jenis";
  kindWrap.appendChild(kind);

  const name = field("Nama proyek (huruf kecil, angka, tanda hubung)");
  const ok = await dialog("Quick App", [kindWrap, name.wrap]);
  if (!ok) {
    return;
  }
  const plan = await call<{ name: string; dir: string; notes: string[] }>("quick_app", {
    kind: kind.value,
    name: name.input.value.trim(),
  });
  banner(`Proyek ${plan.name} dibuat di ${plan.dir}${plan.notes.length ? "\n" + plan.notes.join("\n") : ""}`, "info");
  await refresh();
}

async function loadLog(): Promise<void> {
  const select = el<HTMLSelectElement>("log-select");
  const service = select.value;
  if (!service) {
    return;
  }
  const view = el<HTMLPreElement>("log-view");
  try {
    const lines = await invoke<string[]>("tail_log", { service, lines: 200 });
    view.textContent = lines.length ? lines.join("\n") : "(log masih kosong)";
  } catch (error) {
    view.textContent = String(error);
  }
}

function fillSettings(settings: Settings): void {
  el<HTMLInputElement>("set-tld").value = settings.tld;
  el<HTMLInputElement>("set-http").value = String(settings.http_port);
  el<HTMLInputElement>("set-https").value = String(settings.https_port);
  el<HTMLInputElement>("set-mysql").value = String(settings.mysql_port);
  el<HTMLInputElement>("set-pg").value = String(settings.postgres_port);
  el<HTMLInputElement>("set-php").value = String(settings.php_fastcgi_port);
  el<HTMLSelectElement>("set-web").value = settings.web_server;
  el<HTMLInputElement>("set-keep").value = String(settings.backup_keep);
}

function readSettings(current: Settings): Settings {
  return {
    ...current,
    tld: el<HTMLInputElement>("set-tld").value.trim(),
    http_port: Number(el<HTMLInputElement>("set-http").value),
    https_port: Number(el<HTMLInputElement>("set-https").value),
    mysql_port: Number(el<HTMLInputElement>("set-mysql").value),
    postgres_port: Number(el<HTMLInputElement>("set-pg").value),
    php_fastcgi_port: Number(el<HTMLInputElement>("set-php").value),
    web_server: el<HTMLSelectElement>("set-web").value,
    backup_keep: Number(el<HTMLInputElement>("set-keep").value),
  };
}

let lastSnapshot: Snapshot | null = null;

async function refresh(): Promise<void> {
  const snapshot = await call<Snapshot>("snapshot");
  lastSnapshot = snapshot;
  el("root-path").textContent = snapshot.root;
  renderServices(snapshot.services);
  renderSites(snapshot.sites);
  renderComponents(snapshot.components);
  fillSettings(snapshot.settings);

  const select = el<HTMLSelectElement>("log-select");
  const previous = select.value;
  select.innerHTML = "";
  for (const service of snapshot.services) {
    const option = document.createElement("option");
    option.value = service.id;
    option.textContent = service.display;
    select.appendChild(option);
  }
  if (previous) {
    select.value = previous;
  }

  const notes: string[] = [...snapshot.notes];
  if (!snapshot.elevated) {
    notes.push("Larasan tidak berjalan sebagai Administrator, jadi perubahan file hosts akan ditolak Windows. Jalankan sebagai Administrator saat perlu.");
  }
  banner(notes.join("\n"), notes.length ? "error" : "info");
  if (!notes.length) {
    banner("");
  }
}

function reportText(report: ActionReport): string {
  const parts: string[] = [];
  if (report.started.length) {
    parts.push(`berhasil: ${report.started.join(", ")}`);
  }
  if (report.skipped.length) {
    parts.push(`dilewati: ${report.skipped.join(", ")}`);
  }
  if (report.failed.length) {
    parts.push(`gagal: ${report.failed.join(" | ")}`);
  }
  return parts.join("\n");
}

function wire(): void {
  el("btn-start").addEventListener("click", async () => {
    const report = await call<ActionReport>("start_all");
    banner(reportText(report) || "semua service sudah dicoba dinyalakan", report.failed.length ? "error" : "info");
    await refresh();
  });

  el("btn-stop").addEventListener("click", async () => {
    const report = await call<ActionReport>("stop_all");
    banner(reportText(report) || "semua service berhenti", "info");
    await refresh();
  });

  el("btn-sync").addEventListener("click", async () => {
    const report = await call<SyncReport>("sync_sites");
    const extra = report.skipped_folders.length
      ? `\nFolder dilewati karena namanya tidak bisa jadi nama host: ${report.skipped_folders.join(", ")}`
      : "";
    banner(
      `vhost ditulis: ${report.files_written} berkas, hosts ${report.hosts_changed ? "diperbarui" : "tidak berubah"}${extra}`,
      "info",
    );
    await refresh();
  });

  el("btn-new-app").addEventListener("click", () => void quickAppDialog());
  el("btn-open-www").addEventListener("click", () => void call("open_path", { kind: "www" }));

  el<HTMLSelectElement>("log-select").addEventListener("change", () => void loadLog());

  el("settings-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!lastSnapshot) {
      return;
    }
    const settings = readSettings(lastSnapshot.settings);
    await call("save_settings", { settings });
    banner("Pengaturan disimpan. Service perlu di-restart agar port baru dipakai.", "info");
    await refresh();
  });
}

window.addEventListener("DOMContentLoaded", () => {
  wire();
  void refresh();
});
