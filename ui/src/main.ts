// UI Larasan. Tata letak mengikuti acuan Laragon: daftar service di kiri,
// port di kanan, baris tombol di bawah, dan menu popup dari tombol Menu.

import { invoke } from "./bridge.js";

type ServiceStatus = {
  id: string;
  display: string;
  running: boolean;
  pid: number | null;
  ports: number[];
  uptime_secs: number | null;
  detail: string;
};

type SiteView = { name: string; url: string; root: string; paused: boolean; tls: boolean; php: boolean };

type ComponentView = { id: string; display: string; installed: string[]; active: string | null };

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
  system_php_dir: string | null;
  theme: string;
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

type ActionReport = { started: string[]; failed: string[]; skipped: string[]; notes: string[] };
type Extension = { name: string; enabled: boolean };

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
  postgres: "postgres",
  ngrok: "ngrok",
};

let snapshot: Snapshot | null = null;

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
  m_stop: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="5" y="5" width="14" height="14" rx="2"/></svg>',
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

function banner(message: string, kind: "error" | "info" = "info"): void {
  const node = el<HTMLParagraphElement>("banner");
  if (!message) {
    node.hidden = true;
    node.textContent = "";
    return;
  }
  node.hidden = false;
  node.className = kind === "error" ? "banner" : "banner info";
  node.textContent = message;
}

async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    banner(String(error), "error");
    throw error;
  }
}

function componentOf(serviceId: string): ComponentView | undefined {
  const target = SERVICE_COMPONENT[serviceId];
  return snapshot?.components.find((item) => item.id === target);
}

function serviceVersion(serviceId: string): string {
  return componentOf(serviceId)?.active ?? "";
}

function renderServices(services: ServiceStatus[]): void {
  const list = el<HTMLDivElement>("service-list");
  const ports = el<HTMLDivElement>("port-list");
  list.innerHTML = "";
  ports.innerHTML = "";

  services.forEach((service, index) => {
    const row = document.createElement("div");
    row.className = service.running ? "svc" : "svc svc-idle";

    const toggle = document.createElement("button");
    toggle.className = service.running ? "toggle on" : "toggle";
    toggle.setAttribute("role", "switch");
    toggle.setAttribute("aria-checked", service.running ? "true" : "false");
    toggle.setAttribute("aria-label", `${service.display} service`);
    toggle.title = service.running ? `Stop ${service.display}` : `Start ${service.display}`;
    toggle.addEventListener("click", async () => {
      if (service.running) {
        await call("stop_service", { id: service.id });
      } else {
        await call("start_service", { id: service.id });
      }
      await refresh();
    });
    row.appendChild(toggle);

    const name = document.createElement("span");
    name.className = "svc-name";
    name.textContent = service.display;
    row.appendChild(name);

    const version = document.createElement("span");
    version.className = "svc-version";
    version.textContent = serviceVersion(service.id);
    row.appendChild(version);

    // Keadaan tidak boleh hanya dibawa oleh warna.
    const state = document.createElement("span");
    state.className = "svc-state";
    state.textContent = service.running ? "running" : "stopped";
    row.appendChild(state);

    if (service.running && service.pid) {
      const flag = document.createElement("span");
      flag.className = "svc-flag";
      flag.innerHTML = ICONS.lock;
      flag.title = `Running as Administrator, PID ${service.pid}`;
      row.appendChild(flag);
    }
    list.appendChild(row);

    const portRow = document.createElement("div");
    portRow.className = "port-row";
    const value = document.createElement("span");
    value.className = "port-value";
    value.textContent = service.ports.length ? service.ports.join("/") : "-";
    portRow.appendChild(value);
    if (index === 0) {
      const reload = document.createElement("button");
      reload.className = "link-btn";
      reload.textContent = "Reload";
      reload.addEventListener("click", async () => {
        const report = await call<{ files_written: number; hosts_changed: boolean }>("sync_sites");
        banner(`${report.files_written} vhost files written, hosts ${report.hosts_changed ? "updated" : "unchanged"}`);
        await refresh();
      });
      portRow.appendChild(reload);
    }
    ports.appendChild(portRow);
  });
}

function openPanel(title: string, build: (body: HTMLDivElement) => void, autoHeight = false): void {
  el("panel-title").textContent = title;
  const body = el<HTMLDivElement>("panel-body");
  body.innerHTML = "";
  build(body);
  const panel = el("panel");
  panel.classList.toggle("panel-auto", autoHeight);
  panel.classList.remove("hidden");
}

function closePanel(): void {
  el("panel").classList.add("hidden");
}

async function openLog(serviceId?: string): Promise<void> {
  const services = snapshot?.services ?? [];
  openPanel("Log", (body) => {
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
    const pre = document.createElement("pre");
    pre.style.marginTop = "10px";
    const load = async (): Promise<void> => {
      try {
        const lines = await invoke<string[]>("tail_log", { service: select.value, lines: 200 });
        pre.textContent = lines.length ? lines.join("\n") : "the log is still empty";
      } catch (error) {
        pre.textContent = String(error);
      }
    };
    select.addEventListener("change", () => void load());
    body.appendChild(select);
    body.appendChild(pre);
    void load();
  });
}

async function openPhpIni(): Promise<void> {
  openPanel("php.ini", (body) => {
    const pre = document.createElement("pre");
    invoke<string>("read_php_ini")
      .then((text) => {
        pre.textContent = text;
      })
      .catch((error: unknown) => {
        pre.textContent = String(error);
      });
    body.appendChild(pre);
  });
}

async function openExtensions(): Promise<void> {
  const extensions = await call<Extension[]>("php_extensions");
  openPanel("PHP extensions", (body) => {
    for (const extension of extensions) {
      const row = document.createElement("label");
      row.className = "ext-row";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = extension.enabled;
      box.addEventListener("change", async () => {
        await call("set_php_extension", { name: extension.name, enabled: box.checked });
        banner(`Extension ${extension.name} ${box.checked ? "enabled" : "disabled"}. Restart PHP for it to take effect.`);
      });
      row.appendChild(box);
      row.appendChild(document.createTextNode(extension.name));
      body.appendChild(row);
    }
  });
}

function openSettings(): void {
  if (!snapshot) {
    return;
  }
  const current = snapshot.settings;
  openPanel("Preferences", (body) => {
    const grid = document.createElement("div");
    grid.className = "grid";
    const fields: Array<[string, string, string, string]> = [
      ["TLD", "tld", current.tld, "text"],
      ["Port HTTP", "http_port", String(current.http_port), "number"],
      ["Port HTTPS", "https_port", String(current.https_port), "number"],
      ["Port MySQL", "mysql_port", String(current.mysql_port), "number"],
      ["Port PostgreSQL", "postgres_port", String(current.postgres_port), "number"],
      ["Port PHP FastCGI", "php_fastcgi_port", String(current.php_fastcgi_port), "number"],
      ["Keep backups", "backup_keep", String(current.backup_keep), "number"],
    ];
    const inputs = new Map<string, HTMLInputElement>();
    for (const [label, key, value, type] of fields) {
      const wrap = document.createElement("label");
      wrap.textContent = label;
      const input = document.createElement("input");
      input.type = type;
      input.value = value;
      inputs.set(key, input);
      wrap.appendChild(input);
      grid.appendChild(wrap);
    }

    const webWrap = document.createElement("label");
    webWrap.textContent = "Web server";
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
    web.value = current.web_server;
    webWrap.appendChild(web);
    grid.appendChild(webWrap);

    const themeWrap = document.createElement("label");
    themeWrap.textContent = "Theme";
    const themeSelect = document.createElement("select");
    for (const [value, label] of THEMES) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = label;
      themeSelect.appendChild(option);
    }
    themeSelect.value = current.theme;
    themeSelect.addEventListener("change", () => {
      applyTheme(themeSelect.value);
      void (async () => {
        try {
          await call("save_settings", { settings: { ...current, theme: themeSelect.value } });
          banner(`Theme saved: ${themeSelect.value}.`);
          await refresh();
        } catch {
          banner("The theme could not be saved.", "error");
        }
      })();
    });
    themeWrap.appendChild(themeSelect);
    grid.appendChild(themeWrap);

    const actions = document.createElement("div");
    actions.className = "full";
    const save = document.createElement("button");
    save.textContent = "Save";
    save.className = "link-btn";
    save.addEventListener("click", async () => {
      const settings: Settings = {
        ...current,
        tld: inputs.get("tld")?.value.trim() ?? current.tld,
        http_port: Number(inputs.get("http_port")?.value ?? current.http_port),
        https_port: Number(inputs.get("https_port")?.value ?? current.https_port),
        mysql_port: Number(inputs.get("mysql_port")?.value ?? current.mysql_port),
        postgres_port: Number(inputs.get("postgres_port")?.value ?? current.postgres_port),
        php_fastcgi_port: Number(inputs.get("php_fastcgi_port")?.value ?? current.php_fastcgi_port),
        backup_keep: Number(inputs.get("backup_keep")?.value ?? current.backup_keep),
        web_server: web.value,
        system_php_dir: current.system_php_dir,
        theme: themeSelect.value,
      };
      await call("save_settings", { settings });
      banner("Settings saved. Running services were stopped; press Start to run them on the new ports.");
      await refresh();
    });
    actions.appendChild(save);
    grid.appendChild(actions);
    body.appendChild(grid);
  });
}

async function openQuickApp(kind: string, title: string): Promise<void> {
  const dialog = el<HTMLDialogElement>("dialog");
  el("dialog-title").textContent = title;
  const body = el("dialog-body");
  body.innerHTML = "";
  const wrap = document.createElement("label");
  wrap.textContent = "Project name (lowercase letters, digits, hyphens)";
  const input = document.createElement("input");
  wrap.appendChild(input);
  body.appendChild(wrap);

  // WordPress mengunduh arsip, jadi checksum wajib diisi.
  const needsChecksum = kind === "wordpress";
  const checksumWrap = document.createElement("label");
  checksumWrap.textContent = needsChecksum
    ? "SHA-256 of the WordPress archive (required, see wordpress.org/download)"
    : "SHA-256 (only needed when the project downloads an archive)";
  const checksumInput = document.createElement("input");
  checksumWrap.appendChild(checksumInput);
  checksumWrap.hidden = !needsChecksum;
  body.appendChild(checksumWrap);
  const ok = await new Promise<boolean>((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "ok"), { once: true });
    dialog.showModal();
  });
  if (!ok || !input.value.trim()) {
    return;
  }
  const plan = await call<{ name: string; dir: string }>("quick_app", {
    kind,
    name: input.value.trim(),
    checksum: needsChecksum ? checksumInput.value.trim() : null,
  });
  banner(`Project ${plan.name} created at ${plan.dir}`);
  await refresh();
}

function buildMenu(nodes: MenuNode[], nested = false): HTMLElement {
  const box = document.createElement("div");
  if (nested) {
    box.className = "submenu";
  }
  for (const node of nodes) {
    if (node.separator) {
      const line = document.createElement("div");
      line.className = "menu-sep";
      box.appendChild(line);
      continue;
    }
    const item = document.createElement("div");
    item.className = "menu-item";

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
      item.appendChild(buildMenu(node.submenu, true));
    } else if (node.action) {
      const action = node.action;
      item.addEventListener("click", () => {
        hideMenu();
        action();
      });
    }
    box.appendChild(item);
  }
  return box;
}

function versionSubmenu(componentId: string): MenuNode[] {
  const component = snapshot?.components.find((item) => item.id === componentId);
  if (!component || component.installed.length === 0) {
    return [{ label: "No version installed" }];
  }
  return component.installed.map((version) => ({
    label: version,
    check: version === component.active,
    action: async () => {
      await call("switch_version", { id: componentId, version });
      banner(`${componentId} switched to version ${version}`);
      await refresh();
    },
  }));
}

function serviceMenu(serviceId: string): MenuNode[] {
  const service = snapshot?.services.find((item) => item.id === serviceId);
  const running = service?.running ?? false;
  return [
    { label: running ? `Stop ${service?.display ?? serviceId}` : `Start ${service?.display ?? serviceId}`, action: async () => {
        if (running) {
          await call("stop_service", { id: serviceId });
        } else {
          await call("start_service", { id: serviceId });
        }
        await refresh();
      } },
    { label: "Log", action: () => void openLog(serviceId) },
  ];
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
        { label: "About Larasan", action: () => banner(`Larasan 0.1.3\nRoot: ${snapshot?.root ?? ""}\nHosts: ${snapshot?.hosts_path ?? ""}`) },
      ],
    },
    {
      label: "www",
      icon: "m_www",
      submenu: [
        ...sites.map<MenuNode>((site) => ({ label: site.name, action: () => void call("open_url", { url: site.url }) })),
        { separator: true, label: "" },
        { label: "Open the www folder", action: () => void call("open_path", { kind: "www" }) },
      ],
    },
    {
      label: "Quick app",
      icon: "m_quick",
      submenu: [
        { label: "Blank project", action: () => void openQuickApp("blank", "Blank project") },
        { label: "Laravel", action: () => void openQuickApp("laravel", "Laravel") },
        { label: "WordPress", action: () => void openQuickApp("wordpress", "WordPress") },
      ],
    },
    {
      label: "Tools",
      icon: "m_tools",
      submenu: [
        { label: "Components...", action: openComponents },
        { label: "Log", action: () => void openLog() },
        { label: "Set up components...", icon: "m_tools", action: openSetup },
        { label: "Preferences...", icon: "m_prefs", action: openSettings },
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
        { label: "Backup database", action: () => void openPanel("Backup database", (body) => {
            body.textContent = "Enter a database name and run the backup. Files are written to data/backups.";
            const input = document.createElement("input");
            const run = document.createElement("button");
            run.className = "link-btn";
            run.textContent = "Back up now";
            run.addEventListener("click", async () => {
              const path = await call<string>("backup_now", { engine: "mysql", database: input.value.trim() });
              banner(`Backup written: ${path}`);
            });
            body.appendChild(input);
            body.appendChild(run);
          }) },
        { label: "dir: data", action: () => void call("open_path", { kind: "data" }) },
      ],
    },
    {
      label: "PostgreSQL",
      icon: "m_db",
      check: (snapshot?.services ?? []).some((service) => service.id === "postgres" && service.running),
      submenu: serviceMenu("postgres"),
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
      ? { label: "Stop", icon: "m_stop", action: async () => { await call("stop_all"); await refresh(); } }
      : { label: "Start", icon: "m_stop", action: async () => { await call("start_all"); await refresh(); } },
    { separator: true, label: "" },
    { label: "Preferences...", icon: "m_prefs", action: openSettings },
  ];
}

function showMenu(): void {
  const menu = el<HTMLDivElement>("menu");
  menu.innerHTML = "";
  menu.appendChild(buildMenu(menuNodes()));
  const button = el("menu-button").getBoundingClientRect();
  menu.style.left = `${button.left + 8}px`;
  menu.style.top = `${button.bottom + 2}px`;
  menu.classList.remove("hidden");
}

function hideMenu(): void {
  el("menu").classList.add("hidden");
}

function reportText(report: ActionReport): string {
  const parts: string[] = [];
  if (report.started.length) {
    parts.push(`started: ${report.started.join(", ")}`);
  }
  if (report.skipped.length) {
    parts.push(`skipped: ${report.skipped.join(", ")}`);
  }
  if (report.failed.length) {
    parts.push(`failed: ${report.failed.join(" | ")}`);
  }
  return parts.join("\n");
}

let setupPrompted = false;

async function refresh(): Promise<void> {
  const next = await call<Snapshot>("snapshot");
  snapshot = next;
  applyTheme(next.settings.theme);

  const phpVersion = next.components.find((item) => item.id === "php")?.active ?? "";
  el("window-title").textContent = `Larasan 2026 v0.1.3 [default] php-${phpVersion || "-"} 127.0.0.1 ${next.root}`;

  renderServices(next.services);

  const running = next.services.filter((service) => service.running).length;
  el("toggle-label").textContent = running > 0 ? "Stop" : "Start";
  const toggleButton = el("btn-toggle");
  const toggleIcon = toggleButton.querySelector(".ico");
  if (toggleIcon) {
    toggleIcon.innerHTML = running > 0 ? ICONS.stop : ICONS.start;
  }

  if (!setupPrompted) {
    const installed = (id: string): boolean => (next.components.find((item) => item.id === id)?.installed.length ?? 0) > 0;
    if (!installed("apache") || !installed("php") || !installed("mariadb")) {
      setupPrompted = true;
      openSetup();
    }
  }

  const notes = [...next.notes];
  if (!next.elevated) {
    notes.push("Not running as Administrator: Windows will refuse changes to the hosts file.");
  }
  banner(notes.join("\n"), "error");
}

function wire(): void {
  el("menu-button").addEventListener("click", () => {
    if (el("menu").classList.contains("hidden")) {
      showMenu();
    } else {
      hideMenu();
    }
  });

  document.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    if (!target.closest("#menu") && !target.closest("#menu-button")) {
      hideMenu();
    }
  });

  // Laragon membuka menu dengan klik kanan di mana saja di jendela.
  document.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    const menu = el<HTMLDivElement>("menu");
    menu.innerHTML = "";
    menu.appendChild(buildMenu(menuNodes()));
    menu.style.left = `${event.clientX}px`;
    menu.style.top = `${event.clientY}px`;
    menu.classList.remove("hidden");
  });

  el("panel-close").addEventListener("click", closePanel);
  const aboutText = "Larasan manages a web server, PHP and databases in a single portable folder.";
  el("btn-help").addEventListener("click", () => banner(aboutText));
  el("btn-question").addEventListener("click", () => banner(aboutText));
  el("btn-preferences").addEventListener("click", openSettings);

  for (const [id, action] of [
    ["win-min", "minimize"],
    ["win-max", "maximize"],
    ["win-close", "close"],
  ] as Array<[string, string]>) {
    el(id).addEventListener("click", () => {
      void invoke("window_action", { action });
    });
  }
  wireUpdates();

  el("btn-toggle").addEventListener("click", async () => {
    const button = el<HTMLButtonElement>("btn-toggle");
    if (button.dataset.busy === "1") {
      return;
    }
    const running = (snapshot?.services ?? []).some((service) => service.running);
    button.dataset.busy = "1";
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    const label = el("toggle-label");
    const previous = label.textContent;
    label.textContent = running ? "Stopping..." : "Starting...";
    try {
      const report = await call<ActionReport>(running ? "stop_all" : "start_all");
      banner(reportText(report) || (running ? "All services stopped" : "All services were asked to start"),
        report.failed.length ? "error" : "info");
      await refresh();
    } finally {
      button.dataset.busy = "0";
      button.disabled = false;
      button.removeAttribute("aria-busy");
      if (label.textContent === "Stopping..." || label.textContent === "Starting...") {
        label.textContent = previous;
      }
    }
  });

  el("btn-web").addEventListener("click", () => {
    const site = snapshot?.sites.find((item) => !item.paused);
    if (!site) {
      banner("There are no folders in www yet. Create a project from the Quick app menu.", "error");
      return;
    }
    void call("open_url", { url: site.url });
  });

  el("btn-database").addEventListener("click", () => {
    const rows = (snapshot?.services ?? []).filter((service) => service.id === "mysql" || service.id === "postgres");
    openPanel("Database", (body) => {
      const pre = document.createElement("pre");
      pre.textContent = rows
        .map((service) => `${service.display}: ${service.running ? "running" : "stopped"}, port ${service.ports.join("/")}`)
        .join("\n");
      body.appendChild(pre);
      const hint = document.createElement("p");
      hint.textContent = "Backup and data folders are in the MySQL and PostgreSQL menus.";
      hint.style.marginTop = "10px";
      body.appendChild(hint);
    });
  });

  const setIcon = (buttonId: string, name: string): void => {
    const button = el(buttonId);
    const existing = button.querySelector(".ico");
    if (existing) {
      existing.remove();
    }
    button.prepend(icon(name));
  };
  setIcon("btn-web", "web");
  setIcon("btn-database", "database");
  setIcon("btn-terminal", "terminal");
  setIcon("btn-root", "root");

  el("btn-terminal").addEventListener("click", () => void call("open_path", { kind: "terminal" }));
  el("btn-root").addEventListener("click", () => void call("open_path", { kind: "root" }));
}

// Penyegaran ringan: hanya status proses, tanpa rebuild_specs atau is_elevated.
function startStatusPolling(): void {
  window.setInterval(() => {
    void (async () => {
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
        }
      } catch {
        // Jendela sedang ditutup atau backend sibuk; coba lagi pada putaran berikut.
      }
    })();
  }, 3000);
}

window.addEventListener("DOMContentLoaded", () => {
  wire();
  void refresh();
  startStatusPolling();
});

type UpdateInfo = {
  available: boolean;
  current_version: string;
  version: string | null;
  notes: string | null;
};

type UpdateProgress = { stage: string; downloaded: number; total: number | null };

function wireUpdates(): void {
  const button = el<HTMLButtonElement>("btn-update");
  const popover = el<HTMLDivElement>("update-popover");
  const status = el<HTMLParagraphElement>("update-status");
  const bar = el<HTMLProgressElement>("update-bar");
  const checkButton = el<HTMLButtonElement>("update-check");
  const installButton = el<HTMLButtonElement>("update-install");
  const restartButton = el<HTMLButtonElement>("update-restart");
  let timer = 0;

  const stopPolling = (): void => {
    if (timer !== 0) {
      window.clearInterval(timer);
      timer = 0;
    }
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
  };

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
    if (event.key === "Escape" && !popover.classList.contains("hidden")) {
      hideAll();
    }
  });

  checkButton.addEventListener("click", () => {
    void (async () => {
      stopPolling();
      installButton.hidden = true;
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
        installButton.hidden = false;
      } catch (error) {
        status.textContent = `Could not check for updates: ${String(error)}`;
      }
    })();
  });

  installButton.addEventListener("click", () => {
    void (async () => {
      installButton.hidden = true;
      bar.hidden = false;
      bar.value = 0;
      status.textContent = "Downloading the update...";
      timer = window.setInterval(() => {
        void (async () => {
          try {
            const progress = await invoke<UpdateProgress>("update_progress");
            if (progress.total !== null && progress.total > 0) {
              const percent = Math.round((progress.downloaded / progress.total) * 100);
              bar.value = percent;
              status.textContent = `Downloading the update: ${percent}%`;
            } else if (progress.downloaded > 0) {
              const mb = Math.round(progress.downloaded / 1048576);
              status.textContent = `Downloading the update: ${mb} MB`;
            }
          } catch {
            stopPolling();
          }
        })();
      }, 400);
      try {
        await invoke("install_update");
        stopPolling();
        bar.value = 100;
        status.textContent = "Update installed. Restart Larasan to finish.";
        restartButton.hidden = false;
      } catch (error) {
        stopPolling();
        bar.hidden = true;
        status.textContent = `Update failed: ${String(error)}`;
        installButton.hidden = false;
      }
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
}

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

const THEMES: Array<[string, string]> = [
  ["light", "Light"],
  ["dark", "Dark"],
  ["blue", "Blue"],
];

function applyTheme(name: string): void {
  const chosen = THEMES.some(([value]) => value === name) ? name : "light";
  document.documentElement.dataset.theme = chosen;
}

function megabytes(bytes: number): string {
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

function openSetup(): void {
  openPanel("Set up components", (body) => {
    const box = document.createElement("div");
    box.className = "grid full";
    const intro = document.createElement("p");
    intro.className = "full";
    intro.textContent = "Larasan does not ship Apache, PHP or MariaDB. This panel downloads the newest official Windows build of each one, checks the SHA256 published by the vendor, and unpacks it into the portable folder.";
    const list = document.createElement("div");
    list.className = "full setup-list";
    const status = document.createElement("p");
    status.className = "full";
    status.textContent = "Reading the vendor manifests...";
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
    row.append(installAll, useSystem);
    box.append(intro, list, status, bar, row);
    body.appendChild(box);

    let timer = 0;
    const stopPolling = (): void => {
      if (timer !== 0) {
        window.clearInterval(timer);
        timer = 0;
      }
    };

    const renderPlan = (plan: SetupPlan): void => {
      list.innerHTML = "";
      if (plan.error !== null) {
        status.textContent = `Could not read the vendor manifests: ${plan.error}`;
        return;
      }
      if (plan.items.length === 0) {
        status.textContent = "No components to install.";
        return;
      }
      for (const item of plan.items) {
        const line = document.createElement("div");
        line.className = "setup-row";
        const name = document.createElement("span");
        name.className = "setup-name";
        name.textContent = `${item.display} ${item.version}`;
        const state = document.createElement("span");
        state.className = "setup-state";
        const missing = plan.missing.includes(item.id);
        state.textContent = missing ? "not installed" : "installed";
        line.append(name, state);
        list.appendChild(line);
      }
      installAll.hidden = plan.missing.length === 0;
      status.textContent = plan.missing.length === 0
        ? "Every component is installed. Press Start when you are ready."
        : `${plan.missing.length} component(s) still missing. The download runs from the vendor's own server.`;
      useSystem.hidden = plan.system_php === null;
      if (plan.system_php !== null) {
        useSystem.textContent = `Use the PHP at ${plan.system_php}`;
      }
    };

    const poll = (): void => {
      void (async () => {
        try {
          const progress = await invoke<SetupProgress>("setup_progress");
          if (progress.total !== null && progress.total > 0) {
            bar.hidden = false;
            const percent = Math.round((progress.downloaded / progress.total) * 100);
            bar.value = percent;
            status.textContent = `${progress.component}: ${progress.stage} ${percent}% (${megabytes(progress.downloaded)} of ${megabytes(progress.total)})`;
          } else if (progress.downloaded > 0) {
            bar.hidden = false;
            status.textContent = `${progress.component}: ${progress.stage} ${megabytes(progress.downloaded)}`;
          } else if (progress.component !== "") {
            status.textContent = `${progress.component}: ${progress.stage}`;
          }
          if (progress.error !== null) {
            stopPolling();
            bar.hidden = true;
            status.textContent = `Setup failed: ${progress.error}`;
            installAll.hidden = false;
            return;
          }
          if (!progress.running && progress.stage === "done") {
            stopPolling();
            bar.value = 100;
            status.textContent = `Done: ${progress.finished.join(", ")}. Press Start to run the services.`;
            await refresh();
          }
        } catch (error) {
          stopPolling();
          status.textContent = `Could not read setup progress: ${String(error)}`;
        }
      })();
    };

    installAll.addEventListener("click", () => {
      void (async () => {
        installAll.hidden = true;
        bar.hidden = false;
        bar.value = 0;
        status.textContent = "Starting the download...";
        timer = window.setInterval(poll, 500);
        try {
          await invoke("setup_start", { ids: [] });
        } catch (error) {
          stopPolling();
          status.textContent = `Setup failed: ${String(error)}`;
          installAll.hidden = false;
        }
      })();
    });

    useSystem.addEventListener("click", () => {
      void (async () => {
        try {
          const plan = await invoke<SetupPlan>("setup_plan");
          if (plan.system_php === null) {
            return;
          }
          await invoke("setup_use_system_php", { path: plan.system_php });
          status.textContent = `PHP from ${plan.system_php} will be used. Apache and MariaDB still need to be installed.`;
          await refresh();
        } catch (error) {
          status.textContent = `Could not use the system PHP: ${String(error)}`;
        }
      })();
    });

    void (async () => {
      try {
        const plan = await invoke<SetupPlan>("setup_plan");
        renderPlan(plan);
      } catch (error) {
        status.textContent = `Could not read the vendor manifests: ${String(error)}`;
      }
    })();
  });
}

type ComponentTemplate = {
  id: string;
  display: string;
  homepage: string;
  url_template: string;
  checksum_url_template: string | null;
  notes: string;
};

function openComponents(): void {
  openPanel("Components", (body) => {
    const box = document.createElement("div");
    box.className = "grid full";
    const status = document.createElement("p");
    status.className = "full";
    status.textContent = "Reading the component catalog...";
    const list = document.createElement("div");
    list.className = "full setup-list";
    box.append(status, list);
    body.appendChild(box);

    void (async () => {
      try {
        const templates = await invoke<ComponentTemplate[]>("catalog_templates");
        status.textContent =
          "Larasan does not ship these binaries. Each row installs the version you type from the vendor's own site and checks the SHA256 you provide.";
        for (const template of templates) {
          const view = snapshot?.components.find((item) => item.id === template.id);
          const versions = view?.installed ?? [];

          const row = document.createElement("div");
          row.className = "setup-row";

          const name = document.createElement("span");
          name.className = "setup-name";
          name.textContent = versions.length
            ? `${template.display} — ${versions.join(", ")}`
            : template.display;

          const controls = document.createElement("span");
          controls.className = "setup-actions";

          const versionInput = document.createElement("input");
          versionInput.placeholder = "version";
          versionInput.title = `Version of ${template.display} to install`;
          versionInput.size = 8;
          versionInput.setAttribute("aria-label", `Version for ${template.display}`);

          const checksumInput = document.createElement("input");
          checksumInput.placeholder = "sha256";
          checksumInput.size = 14;
          checksumInput.title = template.checksum_url_template
            ? "Leave empty to read the SHA256 from the vendor's checksum file."
            : "This vendor publishes no checksum file, so paste the SHA256 you trust.";
          checksumInput.setAttribute("aria-label", `SHA256 for ${template.display}`);

          const install = document.createElement("button");
          install.className = "link-btn";
          install.textContent = "Install";
          install.addEventListener("click", () => {
            void (async () => {
              install.disabled = true;
              install.textContent = "Installing...";
              status.textContent = `Installing ${template.display} ${versionInput.value.trim()}...`;
              try {
                await invoke("install_component", {
                  id: template.id,
                  version: versionInput.value.trim(),
                  checksum: checksumInput.value.trim() || null,
                });
                status.textContent = `${template.display} installed.`;
                await refresh();
                openComponents();
              } catch (error) {
                status.textContent = `Could not install ${template.display}: ${String(error)}`;
                install.disabled = false;
                install.textContent = "Install";
              }
            })();
          });

          controls.append(versionInput, checksumInput, install);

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

          row.append(name, controls);
          list.appendChild(row);
        }
      } catch (error) {
        status.textContent = `Could not read the catalog: ${String(error)}`;
      }
    })();
  }, true);
}
