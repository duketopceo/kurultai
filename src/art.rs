//! Kurultai Tono Ring terminal art — human TTY surfaces only.
//!
//! Art is monochrome; `NO_COLOR` needs no special path. `--plain` /
//! `KURULTAI_PLAIN` select the ASCII fallback. `KURULTAI_BANNER` overrides the
//! configured banner mode (`KURULTAI_BANNER=off` keeps machine consumers
//! art-free). Config, TTY, and terminal-width gating stay centralized here.

use std::io::{self, IsTerminal, Write};

/// Compact Unicode banner for `status` / `init` (5 lines, max 23 columns).
pub const YURT_COMPACT: &str = "\
      ╭───────────────╮
      │  ╲    ●    ╱  │
      │  ╱         ╲  │
      ╰───────────────╯
        KURULTAI · yurt";

/// Wide Unicode banner for `--help` when the terminal allows (6 lines, max 67 columns).
pub const YURT_WIDE: &str = "\
          ╭───────────────────────────────────────────────────────╮
          │  ╲                                                 ╱  │
          │  ╲                        ●                        ╱  │
          │  ╱                                                 ╲  │
          ╰───────────────────────────────────────────────────────╯
                         K U R U L T A I   ·   yurt";

/// Compact ASCII fallback for `--plain` / `KURULTAI_PLAIN`.
pub const YURT_PLAIN: &str = "\
      +---------------+
      |  \\    *    /  |
      |  /         \\  |
      +---------------+
        KURULTAI - yurt";

/// Wide ASCII fallback for `--help` with `--plain` / `KURULTAI_PLAIN`.
pub const YURT_PLAIN_WIDE: &str = "\
          +-------------------------------------------------------+
          |  \\                                                 /  |
          |  \\                        *                        /  |
          |  /                                                 \\  |
          +-------------------------------------------------------+
                         K U R U L T A I   -   yurt";

/// Minimum terminal width for compact art (40 columns).
pub const COMPACT_MIN_WIDTH: usize = 40;
/// Minimum terminal width for wide art (80 columns).
pub const WIDE_MIN_WIDTH: usize = 80;

/// Stable markers used by smoke tests to detect Unicode art leakage.
pub const ART_MARKER_BOX: &str = "╭";
pub const ART_MARKER_RING: &str = "●";

/// Preferred banner layout before width and plain-mode selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerLayout {
    Compact,
    Wide,
}

/// Which art string to print when policy allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtVariant {
    Compact,
    Wide,
    Plain,
    PlainWide,
}

impl ArtVariant {
    pub fn as_str(self) -> &'static str {
        match self {
            ArtVariant::Compact => YURT_COMPACT,
            ArtVariant::Wide => YURT_WIDE,
            ArtVariant::Plain => YURT_PLAIN,
            ArtVariant::PlainWide => YURT_PLAIN_WIDE,
        }
    }
}

/// Config `[cli] banner` / runtime presentation mode.
///
/// Accepts TOML/JSON bools (`true`/`false`) and string aliases
/// (`"auto"` / `"always"` / `"never"` / `"on"` / `"off"` / …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BannerMode {
    /// Show only when stdout is a TTY (default).
    #[default]
    Auto,
    /// Always attempt to show, even without a TTY (still width-gated).
    Always,
    /// Never show.
    Never,
}

impl BannerMode {
    /// Parse string aliases used in config files.
    pub fn from_config_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "true" | "always" | "on" => Some(Self::Always),
            "false" | "never" | "off" => Some(Self::Never),
            _ => None,
        }
    }
}

impl<'de> serde::Deserialize<'de> for BannerMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = BannerMode;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("true, false, or \"auto\"")
            }

            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(if v {
                    BannerMode::Always
                } else {
                    BannerMode::Never
                })
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                BannerMode::from_config_str(v).ok_or_else(|| {
                    E::custom(format!(
                        "invalid [cli].banner value {v:?}; expected true, false, or \"auto\""
                    ))
                })
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

/// Whether art may be printed given config and TTY state.
pub fn should_show_banner(mode: BannerMode, stdout_is_tty: bool) -> bool {
    match mode {
        BannerMode::Never => false,
        BannerMode::Always => true,
        BannerMode::Auto => stdout_is_tty,
    }
}

/// Choose the concrete art variant for the preferred layout, plain mode, and width.
///
/// Wide art requires 80 columns; compact art requires 40. Unknown width assumes
/// 80 columns only for explicit non-TTY opt-in (`banner = true`); unknown TTY
/// width degrades to compact via `effective_columns`.
pub fn select_banner_variant(
    preferred: BannerLayout,
    plain: bool,
    columns: Option<usize>,
) -> Option<ArtVariant> {
    let columns = columns.unwrap_or(WIDE_MIN_WIDTH);
    if matches!(preferred, BannerLayout::Wide) && columns >= WIDE_MIN_WIDTH {
        return Some(if plain {
            ArtVariant::PlainWide
        } else {
            ArtVariant::Wide
        });
    }
    if columns >= COMPACT_MIN_WIDTH {
        return Some(if plain {
            ArtVariant::Plain
        } else {
            ArtVariant::Compact
        });
    }
    None
}

/// Write the selected variant followed by a newline when policy and width allow.
pub fn write_banner<W: Write>(
    out: &mut W,
    preferred: BannerLayout,
    mode: BannerMode,
    plain: bool,
    stdout_is_tty: bool,
    columns: Option<usize>,
) -> io::Result<bool> {
    if !should_show_banner(mode, stdout_is_tty) {
        return Ok(false);
    }
    let Some(variant) = select_banner_variant(preferred, plain, columns) else {
        return Ok(false);
    };
    writeln!(out, "{}", variant.as_str())?;
    Ok(true)
}

/// Banner mode override from `KURULTAI_BANNER`; invalid values are ignored.
pub fn env_banner_mode() -> Option<BannerMode> {
    let raw = std::env::var("KURULTAI_BANNER").ok()?;
    BannerMode::from_config_str(&raw)
}

/// Apply the `KURULTAI_BANNER` env override to the configured/CLI banner mode.
pub fn effective_banner_mode(mode: BannerMode) -> BannerMode {
    env_banner_mode().unwrap_or(mode)
}

/// Map detected width to a safe selection width. Unknown TTY width assumes
/// compact; unknown non-TTY width stays unknown unless explicitly opted in.
fn effective_columns(tty: bool, detected: Option<usize>) -> Option<usize> {
    match detected {
        Some(columns) => Some(columns),
        None if tty => Some(COMPACT_MIN_WIDTH),
        None => None,
    }
}

/// Convenience: print Tono Ring art to stdout when policy and width allow.
pub fn print_banner_stdout(
    preferred: BannerLayout,
    mode: BannerMode,
    plain: bool,
) -> io::Result<bool> {
    let stdout = io::stdout();
    let tty = stdout.is_terminal();
    let mode = effective_banner_mode(mode);
    if !should_show_banner(mode, tty) {
        return Ok(false);
    }
    let columns = effective_columns(tty, terminal_columns());
    write_banner(&mut stdout.lock(), preferred, mode, plain, tty, columns)
}

/// Terminal columns from `COLUMNS`, then the stdout TTY size on Unix.
fn terminal_columns() -> Option<usize> {
    if let Some(raw) = std::env::var_os("COLUMNS") {
        if let Some(raw) = raw.to_str() {
            if let Ok(columns) = raw.trim().parse::<usize>() {
                if columns > 0 {
                    return Some(columns);
                }
            }
        }
    }
    stdout_columns()
}

#[cfg(unix)]
fn stdout_columns() -> Option<usize> {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) };
    if rc == 0 && size.ws_col > 0 {
        Some(size.ws_col as usize)
    } else {
        None
    }
}

#[cfg(not(unix))]
fn stdout_columns() -> Option<usize> {
    None
}

/// `KURULTAI_PLAIN` truthy: present and not empty / `0` / `false` / `no` / `off`.
pub fn env_kurultai_plain() -> bool {
    match std::env::var("KURULTAI_PLAIN") {
        Ok(v) => {
            let t = v.trim();
            !(t.is_empty()
                || t.eq_ignore_ascii_case("0")
                || t.eq_ignore_ascii_case("false")
                || t.eq_ignore_ascii_case("no")
                || t.eq_ignore_ascii_case("off"))
        }
        Err(_) => false,
    }
}

/// Effective plain flag from CLI `--plain` and `KURULTAI_PLAIN`.
pub fn effective_plain(cli_plain: bool) -> bool {
    cli_plain || env_kurultai_plain()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_width(text: &str) -> usize {
        text.chars()
            .map(|c| {
                let cp = c as u32;
                let wide = matches!(
                    cp,
                    0x1100..=0x115F
                        | 0x2329..=0x232A
                        | 0x2E80..=0x303E
                        | 0x3041..=0x33FF
                        | 0x3400..=0x4DBF
                        | 0x4E00..=0x9FFF
                        | 0xA000..=0xA4CF
                        | 0xAC00..=0xD7A3
                        | 0xF900..=0xFAFF
                        | 0xFE10..=0xFE19
                        | 0xFE30..=0xFE6F
                        | 0xFF00..=0xFF60
                        | 0xFFE0..=0xFFE6
                        | 0x1F300..=0x1FAFF
                        | 0x20000..=0x3FFFD
                );
                if wide {
                    2
                } else {
                    1
                }
            })
            .sum()
    }

    fn assert_art_shape(art: &str, max_lines: usize, max_width: usize) {
        let lines: Vec<&str> = art.lines().collect();
        assert!((3..=max_lines).contains(&lines.len()));
        assert!(lines.iter().all(|line| render_width(line) <= max_width));
        assert!(!art.contains('\x1b'), "banner must stay monochrome");
    }

    #[test]
    fn selected_tono_ring_art_is_stable() {
        assert_eq!(
            YURT_COMPACT,
            "\
      ╭───────────────╮
      │  ╲    ●    ╱  │
      │  ╱         ╲  │
      ╰───────────────╯
        KURULTAI · yurt"
        );
        assert!(YURT_COMPACT.contains(ART_MARKER_BOX));
        assert!(YURT_COMPACT.contains(ART_MARKER_RING));
        assert!(YURT_WIDE.contains("K U R U L T A I   ·   yurt"));
        assert!(YURT_PLAIN.contains("+---------------"));
        assert!(YURT_PLAIN.contains('*'));
        assert!(YURT_PLAIN_WIDE.contains("K U R U L T A I   -   yurt"));
        assert_eq!(ArtVariant::Compact.as_str(), YURT_COMPACT);
        assert_eq!(ArtVariant::Wide.as_str(), YURT_WIDE);
        assert_eq!(ArtVariant::Plain.as_str(), YURT_PLAIN);
        assert_eq!(ArtVariant::PlainWide.as_str(), YURT_PLAIN_WIDE);
    }

    #[test]
    fn art_fits_compact_and_wide_column_limits() {
        assert_art_shape(YURT_COMPACT, 5, COMPACT_MIN_WIDTH);
        assert_art_shape(YURT_PLAIN, 5, COMPACT_MIN_WIDTH);
        assert_art_shape(YURT_WIDE, 6, WIDE_MIN_WIDTH);
        assert_art_shape(YURT_PLAIN_WIDE, 6, WIDE_MIN_WIDTH);
        assert!(YURT_COMPACT.lines().all(|line| render_width(line) <= 23));
        assert!(YURT_WIDE.lines().all(|line| render_width(line) <= 67));
    }

    #[test]
    fn render_width_counts_wide_characters_as_two_columns() {
        assert_eq!(render_width("界"), 2);
        assert_eq!(render_width("a界b"), 4);
        assert_eq!(render_width("╭─●─╮"), 5);
    }

    #[test]
    fn effective_columns_falls_back_to_compact_for_unknown_tty_width() {
        assert_eq!(effective_columns(true, Some(100)), Some(100));
        assert_eq!(effective_columns(true, None), Some(COMPACT_MIN_WIDTH));
        assert_eq!(effective_columns(false, None), None);
        assert_eq!(effective_columns(false, Some(80)), Some(80));
    }

    #[test]
    fn policy_matrix_tty_and_modes() {
        assert!(should_show_banner(BannerMode::Auto, true));
        assert!(!should_show_banner(BannerMode::Auto, false));
        assert!(should_show_banner(BannerMode::Always, false));
        assert!(!should_show_banner(BannerMode::Never, true));
    }

    #[test]
    fn width_and_plain_select_variant() {
        assert_eq!(
            select_banner_variant(BannerLayout::Compact, false, Some(80)),
            Some(ArtVariant::Compact)
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Compact, false, Some(39)),
            None
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Wide, false, Some(80)),
            Some(ArtVariant::Wide)
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Wide, false, Some(79)),
            Some(ArtVariant::Compact)
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Wide, false, Some(39)),
            None
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Wide, true, Some(80)),
            Some(ArtVariant::PlainWide)
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Wide, true, Some(79)),
            Some(ArtVariant::Plain)
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Compact, true, Some(40)),
            Some(ArtVariant::Plain)
        );
        assert_eq!(
            select_banner_variant(BannerLayout::Wide, false, None),
            Some(ArtVariant::Wide)
        );
    }

    #[test]
    fn banner_mode_from_config_str_aliases() {
        assert_eq!(BannerMode::from_config_str("auto"), Some(BannerMode::Auto));
        assert_eq!(
            BannerMode::from_config_str("TRUE"),
            Some(BannerMode::Always)
        );
        assert_eq!(BannerMode::from_config_str("off"), Some(BannerMode::Never));
        assert_eq!(BannerMode::from_config_str("sometimes"), None);
    }

    #[test]
    fn write_banner_writes_selected_art_or_nothing() {
        let mut buf = Vec::new();
        let shown = write_banner(
            &mut buf,
            BannerLayout::Compact,
            BannerMode::Always,
            false,
            false,
            Some(80),
        )
        .unwrap();
        assert!(shown);
        assert_eq!(String::from_utf8(buf).unwrap(), format!("{YURT_COMPACT}\n"));

        let mut buf = Vec::new();
        let shown = write_banner(
            &mut buf,
            BannerLayout::Compact,
            BannerMode::Always,
            true,
            false,
            Some(80),
        )
        .unwrap();
        assert!(shown);
        assert_eq!(String::from_utf8(buf).unwrap(), format!("{YURT_PLAIN}\n"));

        let mut buf = Vec::new();
        let shown = write_banner(
            &mut buf,
            BannerLayout::Wide,
            BannerMode::Always,
            false,
            false,
            Some(79),
        )
        .unwrap();
        assert!(shown);
        assert_eq!(String::from_utf8(buf).unwrap(), format!("{YURT_COMPACT}\n"));

        let mut buf = Vec::new();
        let shown = write_banner(
            &mut buf,
            BannerLayout::Wide,
            BannerMode::Always,
            false,
            false,
            Some(39),
        )
        .unwrap();
        assert!(!shown);
        assert!(buf.is_empty());

        let mut buf = Vec::new();
        let shown = write_banner(
            &mut buf,
            BannerLayout::Compact,
            BannerMode::Auto,
            false,
            false,
            Some(80),
        )
        .unwrap();
        assert!(!shown);
        assert!(buf.is_empty());
    }
}
