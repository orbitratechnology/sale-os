//! `cargo run -p pos-app`: the till on this machine's desktop. Packages (`nsh package`) start the
//! same root from a host `nsh` generates, so nothing the app needs may be set up only here.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    platform::run_app(
        platform::AppSource::Rust(root()),
        platform::AppOptions {
            title: "Sale OS".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "dev.saleos.pos".to_owned(),
            size: (1366, 768),
            #[cfg(debug_assertions)]
            asset_base: dev_assets(),
            data_dir: data_dir(),
            ..Default::default()
        },
    )
}

/// Where a package keeps its data; without this `cargo run` would use a folder named `default`,
/// and miss the shop that `cargo xtask seed` made.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn data_dir() -> Option<std::path::PathBuf> {
    let from = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
    let base = if cfg!(windows) {
        from("APPDATA")
    } else if cfg!(target_os = "macos") {
        from("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        from("XDG_DATA_HOME").or_else(|| from("HOME").map(|home| home.join(".local/share")))
    };
    base.map(|base| base.join("dev.saleos.pos"))
}

/// A package carries the crate's assets under `@<crate>`; `cargo run` lays them out the same way.
#[cfg(all(
    debug_assertions,
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn dev_assets() -> Option<nsh_core::image::AssetBase> {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let base = here.join(".nsh/cargo-run");
    for part in ["icons", "fonts", "things"] {
        let to = base.join("@pos-app").join(part);
        std::fs::create_dir_all(&to).ok()?;
        for file in std::fs::read_dir(here.join("assets").join(part)).ok()?.flatten() {
            std::fs::copy(file.path(), to.join(file.file_name())).ok()?;
        }
    }
    std::fs::copy(here.join("assets/tray.png"), base.join("@pos-app/tray.png")).ok()?;
    Some(nsh_core::image::AssetBase::Directory(base))
}

/// The app, or the component gallery in a debug build started with `--gallery`.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn root() -> platform::Root {
    #[cfg(debug_assertions)]
    if std::env::args().any(|a| a == "--gallery") {
        return pos_app::dress(platform::Root::of::<pos_app::ui::gallery::Gallery>());
    }
    pos_app::dress(platform::Root::of::<pos_app::App>())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn main() {}
