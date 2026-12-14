use std::io::{self, IsTerminal, Write};
use std::os::fd::{BorrowedFd, RawFd};

pub const STDIN_FD: RawFd = 0;
pub const STDOUT_FD: RawFd = 1;

pub fn stdin() -> BorrowedFd<'static> {
    // SAFETY: descriptor 0 stays open for the life of the process; the shell never closes it.
    unsafe { BorrowedFd::borrow_raw(STDIN_FD) }
}

pub fn stdout() -> BorrowedFd<'static> {
    // SAFETY: descriptor 1 stays open for the life of the process; the shell never closes it.
    unsafe { BorrowedFd::borrow_raw(STDOUT_FD) }
}

pub type Termios = rustix::termios::Termios;

static STARTUP_TERMIOS: std::sync::OnceLock<Termios> = std::sync::OnceLock::new();

pub fn install_panic_hook() {
    capture_startup_termios();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if STARTUP_TERMIOS.get().is_some() {
            let stdout = stdout();
            let _ = rustix::io::write(stdout, b"\x1b[?2004l\x1b[?25h");
            restore_startup_termios();
        }
        previous(info);
    }));
}

pub fn restore_startup_termios() {
    if let Some(termios) = STARTUP_TERMIOS.get() {
        let _ = rustix::termios::tcsetattr(stdin(), rustix::termios::OptionalActions::Now, termios);
    }
}

/// Capture the login terminal modes once; later captures are no-ops. The
/// fatal crash handlers read this back, so capture it before installing them.
pub fn capture_startup_termios() {
    if let Ok(termios) = save_termios() {
        let _ = STARTUP_TERMIOS.set(termios);
    }
}

/// A copy of the captured login modes, if capture succeeded.
pub fn startup_termios() -> Option<Termios> {
    STARTUP_TERMIOS.get().cloned()
}

pub struct RawMode {
    orig: Termios,
}

impl RawMode {
    pub fn enable() -> io::Result<Self> {
        let stdin = stdin();
        let orig = rustix::termios::tcgetattr(stdin)?;

        let mut raw = orig.clone();
        raw.make_raw();
        raw.special_codes[rustix::termios::SpecialCodeIndex::VMIN] = 0;
        raw.special_codes[rustix::termios::SpecialCodeIndex::VTIME] = 0;

        rustix::termios::tcsetattr(stdin, rustix::termios::OptionalActions::Drain, &raw)?;

        let _ = io::stdout().write_all(b"\x1b[?2004h");
        let _ = io::stdout().flush();

        Ok(Self { orig })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = io::stdout().write_all(b"\x1b[?2004l");
        let _ = io::stdout().flush();
        let stdin = stdin();
        let _ =
            rustix::termios::tcsetattr(stdin, rustix::termios::OptionalActions::Now, &self.orig);
    }
}

pub(crate) struct ForegroundMode {
    original: Option<Termios>,
}

impl ForegroundMode {
    pub(crate) fn enable() -> io::Result<Self> {
        if !io::stdin().is_terminal() {
            return Ok(Self { original: None });
        }
        let stdin = stdin();
        let original = rustix::termios::tcgetattr(stdin)?;
        let mut active = original.clone();
        active.local_modes.insert(rustix::termios::LocalModes::ISIG);
        rustix::termios::tcsetattr(stdin, rustix::termios::OptionalActions::Drain, &active)?;
        Ok(Self {
            original: Some(original),
        })
    }
}

impl Drop for ForegroundMode {
    fn drop(&mut self) {
        if let Some(original) = self.original.as_ref() {
            let stdin = stdin();
            let _ = rustix::termios::tcsetattr(
                stdin,
                rustix::termios::OptionalActions::Now,
                original,
            );
        }
    }
}

pub fn term_size() -> (u16, u16) {
    let stdout = stdout();
    match rustix::termios::tcgetwinsize(stdout) {
        Ok(ws) if ws.ws_col > 0 => (ws.ws_row, ws.ws_col),
        _ => (24, 80),
    }
}

pub fn write_osc133_a() { write_osc133("A", None); }
pub fn write_osc133_b() { write_osc133("B", None); }
pub fn write_osc133_c() { write_osc133("C", None); }
pub fn write_osc133_d(status: i32) { write_osc133("D", Some(status)); }

fn write_osc133(kind: &str, status: Option<i32>) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| {
        std::env::var_os("ISH_TEST_SUPPRESS_OSC133").as_deref() != Some(std::ffi::OsStr::new("1"))
    }) {
        return;
    }
    use std::io::{IsTerminal, Write as _};
    let mut stdout = io::stdout().lock();
    if !stdout.is_terminal() {
        return;
    }
    let result = match status {
        Some(code) => write!(stdout, "\x1b]133;{kind};{code}\x07"),
        None => write!(stdout, "\x1b]133;{kind}\x07"),
    };
    let _ = result;
    let _ = stdout.flush();
}

pub fn write_osc7501_idle() { write_osc7501("idle"); }
pub fn write_osc7501_working() { write_osc7501("working"); }

fn write_osc7501(state: &str) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| {
        std::env::var_os("ISH_TEST_SUPPRESS_OSC7501").as_deref() != Some(std::ffi::OsStr::new("1"))
    }) {
        return;
    }
    use std::io::{IsTerminal, Write as _};
    let mut stdout = std::io::stdout().lock();
    if !stdout.is_terminal() {
        return;
    }
    let _ = write!(stdout, "\x1b]7501;state={state}:app=ish\x07");
    let _ = stdout.flush();
}

pub fn save_termios() -> io::Result<Termios> {
    let stdin = stdin();
    Ok(rustix::termios::tcgetattr(stdin)?)
}

pub struct TermWriter {
    buf: Vec<u8>,
}

impl Default for TermWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl TermWriter {
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(2048),
        }
    }

    pub fn clear_buffer(&mut self) {
        self.buf.clear();
    }

    pub fn buffer_len(&self) -> usize {
        self.buf.len()
    }

    pub fn flush_to_stdout(&mut self) -> io::Result<()> {
        if !self.buf.is_empty() {
            let mut stdout = io::stdout().lock();
            stdout.write_all(&self.buf)?;
            stdout.flush()?;
            self.buf.clear();
        }
        Ok(())
    }

    pub fn write_str(&mut self, s: &str) {
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub fn clear_screen(&mut self) {
        self.write_str("\x1b[H\x1b[2J");
    }

    pub fn clear_to_end_of_screen(&mut self) {
        self.write_str("\x1b[J");
    }

    pub fn clear_to_end_of_line(&mut self) {
        self.write_str("\x1b[K");
    }

    pub fn hide_cursor(&mut self) {
        self.write_str("\x1b[?25l");
    }

    pub fn show_cursor(&mut self) {
        self.write_str("\x1b[?25h");
    }

    pub fn carriage_return(&mut self) {
        self.write_str("\r");
    }

    pub fn move_cursor_right(&mut self, n: u16) {
        if n > 0 {
            self.push_csi(n, b'C');
        }
    }

    pub fn move_cursor_up(&mut self, n: u16) {
        if n > 0 {
            self.push_csi(n, b'A');
        }
    }

    pub fn move_cursor_down(&mut self, n: u16) {
        if n > 0 {
            self.push_csi(n, b'B');
        }
    }

    pub fn save_cursor(&mut self) {
        self.write_str("\x1b7");
    }

    pub fn restore_cursor(&mut self) {
        self.write_str("\x1b8");
    }

    fn push_csi(&mut self, n: u16, suffix: u8) {
        self.buf.extend_from_slice(b"\x1b[");
        let mut tmp = [0u8; 5];
        let mut i = tmp.len();
        let mut val = n;
        loop {
            i -= 1;
            tmp[i] = b'0' + (val % 10) as u8;
            val /= 10;
            if val == 0 {
                break;
            }
        }
        self.buf.extend_from_slice(&tmp[i..]);
        self.buf.push(suffix);
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.buf
    }
}

impl Write for TermWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_to_stdout()
    }
}
