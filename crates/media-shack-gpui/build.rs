fn main() {
    #[cfg(target_os = "windows")]
    {
        let icon_path = "../../src-tauri/icons/icon.ico";
        println!("cargo:rerun-if-changed={icon_path}");
        let mut res = tauri_winres::WindowsResource::new();
        // `set_icon` already embeds the icon under ID 32512 (IDI_APPLICATION).
        res.set_icon(icon_path);
        res.set("ProductName", "Media Shack (GPUI)");
        res.set(
            "FileDescription",
            "Media Shack (GPUI) — native GPU-accelerated local video archiving, triage, and repair desktop app",
        );
        if let Err(err) = res.compile() {
            panic!("failed to compile Windows icon resource for media-shack-gpui: {err}");
        }
    }
}
