// Jembatan ke Tauri. UI dijalankan dari protokol aplikasi tanpa bundler,
// jadi modul npm tidak bisa diimpor langsung: panggilan diteruskan ke
// jembatan internal yang selalu disuntikkan Tauri ke jendela.

type Internals = {
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>;
};

export async function invoke<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  const internals = (window as unknown as { __TAURI_INTERNALS__?: Internals })
    .__TAURI_INTERNALS__;
  if (!internals || typeof internals.invoke !== "function") {
    throw new Error("Tauri bridge is not available. Open this window from the Larasan app.");
  }
  return (await internals.invoke(command, args)) as T;
}
