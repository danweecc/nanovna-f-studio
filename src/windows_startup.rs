use eframe::{NativeOptions, Renderer, egui_wgpu::WgpuSetup};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Once},
};

fn log_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("NanoVNA-F Studio")
        .join("startup.log")
}

fn log(message: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(log_path())
    {
        let _ = writeln!(file, "{message}");
    }
}

pub fn configure(mut options: NativeOptions) -> NativeOptions {
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if !std::env::args_os().any(|s| s == "--fallback") {
        let _ = std::fs::write(path, format!("{} startup\n", crate::STUDIO_TITLE));
    }
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(&format!("Panic: {info}"));
        original(info);
    }));
    if std::env::args_os().any(|s| s == "--opengl") {
        log("Starting OpenGL");
        options.renderer = Renderer::Glow;
        return options;
    }
    options.renderer = Renderer::Wgpu;
    let software = std::env::args_os().any(|s| s == "--software");
    log(if software {
        "Starting DirectX 12 software"
    } else {
        "Starting DirectX 12"
    });
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        if software {
            setup.native_adapter_selector = Some(Arc::new(|adapters, surface| {
                adapters
                    .iter()
                    .find(|a| {
                        a.get_info().device_type == wgpu::DeviceType::Cpu
                            && surface.is_none_or(|s| a.is_surface_supported(s))
                    })
                    .cloned()
                    .ok_or_else(|| "Windows software adapter unavailable".to_owned())
            }));
        }
    }
    options
}

pub fn initialized(cc: &eframe::CreationContext<'_>) {
    if let Some(render) = &cc.wgpu_render_state {
        let info = render.adapter.get_info();
        log(&format!(
            "Adapter: {} ({:?}, {:?})",
            info.name, info.backend, info.device_type
        ));
    }
    log("Graphics initialized");
}

pub fn first_ui() {
    static FIRST: Once = Once::new();
    FIRST.call_once(|| log("First UI pass started"));
}

pub fn failed(err: &eframe::Error) {
    log(&format!("Startup error: {err}"));
    if matches!(err, eframe::Error::Wgpu(_))
        && !std::env::args_os().any(|s| s == "--opengl" || s == "--software")
    {
        log("Retrying with OpenGL");
        if let Ok(exe) = std::env::current_exe()
            && std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .args(["--opengl", "--fallback"])
                .spawn()
                .is_ok()
        {
            return;
        }
    }
    rfd::MessageDialog::new().set_title(crate::STUDIO_TITLE)
       .set_description(format!("Studio could not start. Try another graphics mode from the Start menu.\n\n{err}\n\nLog: {}",log_path().display()))
       .set_level(rfd::MessageLevel::Error).show();
}
