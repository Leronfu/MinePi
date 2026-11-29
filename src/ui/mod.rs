pub mod screens;

pub const ASCII_BANNER: &str = "\
███╗   ███╗██╗███╗   ██╗███████╗██████╗ ██╗
████╗ ████║██║████╗  ██║██╔════╝██╔══██╗██║
██╔████╔██║██║██╔██╗ ██║█████╗  ██████╔╝██║
██║╚██╔╝██║██║██║╚██╗██║██╔══╝  ██╔═══╝ ██║
██║ ╚═╝ ██║██║██║ ╚████║███████╗██║     ██║
╚═╝     ╚═╝╚═╝╚═╝  ╚═══╝╚══════╝╚═╝     ╚═╝";

pub const ASCII_SAFE_BANNER: &str = "\
 __  __ _            ____  _ 
|  \\/  (_)_ __   ___|  _ \\(_)
| |\\/| | | '_ \\ / _ \\ |_) | |
| |  | | | | | |  __/  __/| |
|_|  |_|_|_| |_|\\___|_|   |_|";

pub fn get_banner(ascii_safe: bool) -> &'static str {
    if ascii_safe {
        ASCII_SAFE_BANNER
    } else {
        ASCII_BANNER
    }
}

/// Returns true if the terminal width and height can comfortably display the full 6-line banner.
pub fn should_show_full_banner(width: u16, height: u16) -> bool {
    width >= 48 && height >= 22
}

pub fn check_mark(ascii_safe: bool, checked: bool) -> &'static str {
    match (ascii_safe, checked) {
        (true, true) => "[x]",
        (true, false) => "[ ]",
        (false, true) => "[✓]",
        (false, false) => "[ ]",
    }
}

pub fn bullet(ascii_safe: bool) -> &'static str {
    if ascii_safe {
        "*"
    } else {
        "•"
    }
}

pub fn spinner_frame(ascii_safe: bool, tick: u64) -> &'static str {
    if ascii_safe {
        const FRAMES: [&str; 4] = ["|", "/", "-", "\\"];
        FRAMES[(tick as usize) % FRAMES.len()]
    } else {
        const FRAMES: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
        FRAMES[(tick as usize) % FRAMES.len()]
    }
}

pub fn is_ascii_terminal() -> bool {
    if let Ok(lang) = std::env::var("LANG") {
        let l = lang.to_lowercase();
        if !l.contains("utf-8") && !l.contains("utf8") {
            return true;
        }
    }
    if let Ok(lc_all) = std::env::var("LC_ALL") {
        let l = lc_all.to_lowercase();
        if !l.contains("utf-8") && !l.contains("utf8") {
            return true;
        }
    }
    false
}
