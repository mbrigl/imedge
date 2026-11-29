//! Text from outside made safe to print on an operator's terminal. The migration of a PHP node
//! runs as root at a terminal and prints text the service user chose: names from a dump, the
//! replies of a Redis server, and rrdcached's messages. A control character in such text could
//! move the cursor, rewrite a line, set the window title, or, through a terminal's bug, type into
//! the operator's shell.

use std::fmt::Write;

/// `text` with every control character but a newline and a tab written as `\xNN`: the C0 controls
/// (such as ESC and CR), DEL, and the C1 controls U+0080 to U+009F (such as CSI, U+009B).
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let code = u32::from(c);
        let control = code < 0x20 || (0x7f..=0x9f).contains(&code);
        if control && c != '\n' && c != '\t' {
            let _ = write!(out, "\\x{code:02x}");
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Review 5 of 2026-11-29, should-fix 1: the escape sequences a terminal acts on are written
    // out, not passed on; a newline, a tab, and other characters stay as they are.
    #[test]
    fn a_control_character_is_written_out_and_text_stays() {
        assert_eq!(printable("\u{1b}[2J"), "\\x1b[2J");
        assert_eq!(
            printable("\u{1b}]52;c;cm0gLXJmIC8K\u{7}"),
            "\\x1b]52;c;cm0gLXJmIC8K\\x07"
        );
        assert_eq!(printable("refused\rdone"), "refused\\x0ddone");
        assert_eq!(printable("\u{9b}2J"), "\\x9b2J");
        assert_eq!(printable("a\u{7f}b\u{0}"), "a\\x7fb\\x00");
        assert_eq!(printable("line\n\tnext ä €"), "line\n\tnext ä €");
    }
}
