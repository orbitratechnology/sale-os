//! `cargo xtask window-smoke [SHOT.png]`: opens the till's real window on a virtual screen, in an
//! empty home folder, and checks that it shows its first page and keeps running. What the pages do
//! is covered by the headless tests of `pos-app`.
//!
//! Linux only. Needs `cargo build -p pos-app` first, and xvfb, dbus, xdotool and imagemagick.

use anyhow::{Context, Result, bail, ensure};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

pub fn run(root: &Path, shot: Option<&String>) -> Result<()> {
    let app = root.join("target/debug/sale-os");
    ensure!(app.exists(), "run `cargo build -p pos-app` first");
    let shot = shot.map_or_else(|| root.join("target/window.png"), PathBuf::from);

    let desk = Desk::new()?;
    let mut till = desk.open(&app)?;
    std::thread::sleep(Duration::from_secs(4));
    ensure!(!till.ended()?, "the till closed by itself");
    desk.picture(&shot)?;
    close(&mut till)?;

    // A page with text and buttons has many colours; an empty window has one or two.
    let colours: u32 = text(Command::new("identify").args(["-format", "%k"]).arg(&shot))?.parse()?;
    ensure!(colours > 20, "the window is empty ({colours} colours)");
    println!(
        "the till opened its window ({colours} colours): {}",
        shot.display()
    );
    Ok(())
}

/// Closing keeps a backup, and has to end before the message bus does.
pub fn close(till: &mut Program) -> Result<()> {
    text(Command::new("kill").arg(till.id().to_string()))?;
    let start = Instant::now();
    while !till.ended()? {
        ensure!(
            start.elapsed() < PATIENCE,
            "the till did not close within {} seconds",
            PATIENCE.as_secs()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// A virtual screen with a message bus and an empty home folder. The till is closed before it goes.
pub struct Desk {
    home: Home,
    display: String,
    address: String,
    _screen: Program,
    _bus: Program,
}

impl Desk {
    pub fn new() -> Result<Self> {
        ensure!(cfg!(target_os = "linux"), "a virtual screen needs Linux");
        let home = Home::new()?;
        let mut screen = Program::start("Xvfb", &["-displayfd", "1", "-screen", "0", "1366x768x24"])?;
        let display = format!(":{}", screen.first_line()?);
        let mut bus = Program::start("dbus-daemon", &["--session", "--nofork", "--print-address"])?;
        let address = bus.first_line()?;
        Ok(Self {
            home,
            display,
            address,
            _screen: screen,
            _bus: bus,
        })
    }

    /// Where the till keeps its data.
    pub fn data(&self) -> PathBuf {
        self.home.0.join("data/dev.saleos.pos")
    }

    /// Starts the till, and waits for its window.
    pub fn open(&self, app: &Path) -> Result<Program> {
        let home = &self.home.0;
        let mut till = Command::new(app);
        till.env("DISPLAY", &self.display)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("HOME", home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            // Drawn without a graphics card.
            .env("GSK_RENDERER", "cairo")
            .env("GDK_BACKEND", "x11")
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
        let mut till = Program(till.spawn().context("starting the till")?);
        let found = till.wait_until(|| Ok(!self.windows()?.is_empty()))?;
        ensure!(found, "no window after {} seconds", PATIENCE.as_secs());
        Ok(till)
    }

    fn windows(&self) -> Result<Vec<String>> {
        let out = self
            .hand()
            .args(["search", "--onlyvisible", "--name", "Sale OS"])
            .output()
            .context("xdotool")?;
        Ok(String::from_utf8(out.stdout)?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// Gives the till's window the keyboard, as a window manager would.
    pub fn focus(&self) -> Result<()> {
        let windows = self.windows()?;
        let window = windows.last().context("the till has no window")?;
        self.act(&["windowfocus", "--sync", window])
    }

    /// Mouse and keyboard: the arguments of `xdotool`, which does them one after another.
    pub fn act(&self, what: &[&str]) -> Result<()> {
        text(self.hand().args(what)).map(|_| ())
    }

    fn hand(&self) -> Command {
        let mut hand = Command::new("xdotool");
        hand.env("DISPLAY", &self.display);
        hand
    }

    pub fn picture(&self, to: &Path) -> Result<()> {
        let mut grab = Command::new("import");
        text(
            grab.args(["-window", "root"])
                .arg(to)
                .env("DISPLAY", &self.display),
        )
        .map(|_| ())
    }
}

/// What a command printed, once it has succeeded.
pub fn text(command: &mut Command) -> Result<String> {
    let out = command.output().with_context(|| format!("{command:?}"))?;
    if !out.status.success() {
        bail!("{command:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// A program that ends with this check, however the check ends.
pub struct Program(Child);

impl Program {
    fn start(name: &str, args: &[&str]) -> Result<Self> {
        let child = Command::new(name)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        Ok(Self(child.with_context(|| format!("starting {name}"))?))
    }

    fn first_line(&mut self) -> Result<String> {
        let mut line = String::new();
        let out = self.0.stdout.as_mut().context("its output is not read")?;
        BufReader::new(out).read_line(&mut line)?;
        ensure!(!line.trim().is_empty(), "it ended without a word");
        Ok(line.trim().to_owned())
    }

    pub fn id(&self) -> u32 {
        self.0.id()
    }

    pub fn ended(&mut self) -> Result<bool> {
        Ok(self.0.try_wait()?.is_some())
    }

    fn wait_until(&mut self, mut done: impl FnMut() -> Result<bool>) -> Result<bool> {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            if done()? {
                return Ok(true);
            }
            ensure!(!self.ended()?, "the till closed by itself");
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(false)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// An empty home folder, gone afterwards.
struct Home(PathBuf);

impl Home {
    fn new() -> Result<Self> {
        let home = Self(std::env::temp_dir().join(format!("sale-os-window-{}", std::process::id())));
        let run = home.0.join("run");
        std::fs::create_dir_all(&run)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(home)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
