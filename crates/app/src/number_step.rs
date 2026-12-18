//! Increment / decrement the number at a cursor. Pure: finds a plain decimal number (optional `-`, digits, optional
//! `.digits`) in one line and returns its replacement. Hex (`0x1F`) and exponents (`1e5`) are not numbers.

use std::ops::Range;

/// Numbers with more digits than this are left alone (the arithmetic is exact `i128`, and such a value is an id, not a count).
const MAX_DIGITS: usize = 18;

/// Step sizes of the commands, in tenths (so `0.1` needs no floating point).
pub const STEP_ONE: i64 = 10;
pub const STEP_TENTH: i64 = 1;
pub const STEP_TEN: i64 = 100;

struct Number {
    /// Character range including the sign.
    range: Range<usize>,
    negative: bool,
    int_digits: String,
    frac_digits: String,
}

/// The first number in `line` touching the character range `touch` (a cursor is an empty range), stepped by `tenths` tenths
/// (negative to decrement). Returns the character range to replace and its new text; `None` if there is no number or
/// stepping it would overflow.
pub fn step_number(line: &str, touch: Range<usize>, tenths: i64) -> Option<(Range<usize>, String)> {
    let chars: Vec<char> = line.chars().collect();
    let n = numbers(&chars).into_iter().find(|n| n.range.start <= touch.end && n.range.end >= touch.start)?;
    let scale = n.frac_digits.len().max(usize::from(tenths % 10 != 0));
    let digits = |s: &str| s.parse::<i128>().ok();
    let frac_pad = format!("{:0<scale$}", n.frac_digits);
    let magnitude = digits(&format!("{}{}", n.int_digits, frac_pad))?;
    let value = if n.negative { -magnitude } else { magnitude };
    let delta = i128::from(tenths) * 10i128.pow(scale as u32) / 10;
    let result = value.checked_add(delta)?;
    // Leading zeros (`009`) keep the width.
    let width = if n.int_digits.len() > 1 && n.int_digits.starts_with('0') { n.int_digits.len() } else { 1 };
    let abs = result.unsigned_abs().to_string();
    let abs = format!("{abs:0>w$}", w = width + scale);
    let (int, frac) = abs.split_at(abs.len() - scale);
    let sign = if result < 0 { "-" } else { "" };
    let text = if scale == 0 { format!("{sign}{int}") } else { format!("{sign}{int}.{frac}") };
    Some((n.range, text))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Plain decimal numbers of a line, left to right.
fn numbers(chars: &[char]) -> Vec<Number> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // `.5` is a number unless the dot follows a word (`a.5`) or another dot (`1..5`).
        let leading_dot = chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit) && (i == 0 || !(is_word(chars[i - 1]) || chars[i - 1] == '.'));
        if !chars[i].is_ascii_digit() && !leading_dot {
            i += 1;
            continue;
        }
        let start = i;
        let hex = chars[i] == '0' && matches!(chars.get(i + 1), Some('x' | 'X'));
        let int_end = if leading_dot { i } else { run_of_digits(chars, i) };
        i = int_end;
        if hex {
            while chars.get(i).is_some_and(|c| c.is_ascii_hexdigit() || *c == 'x' || *c == 'X' || *c == '_') {
                i += 1;
            }
            continue;
        }
        let mut frac_end = int_end;
        if chars.get(int_end) == Some(&'.') && chars.get(int_end + 1).is_some_and(char::is_ascii_digit) {
            frac_end = run_of_digits(chars, int_end + 1);
            i = frac_end;
        }
        if is_exponent(chars, i) {
            i += 1;
            i += usize::from(matches!(chars.get(i), Some('+' | '-')));
            i = run_of_digits(chars, i);
            continue;
        }
        let int_digits: String = chars[start..int_end].iter().collect();
        let frac_digits: String = if frac_end > int_end { chars[int_end + 1..frac_end].iter().collect() } else { String::new() };
        if int_digits.len() + frac_digits.len() > MAX_DIGITS {
            continue;
        }
        let negative = start > 0 && chars[start - 1] == '-' && (start < 2 || !(is_word(chars[start - 2]) || chars[start - 2] == '.'));
        out.push(Number { range: start - usize::from(negative)..frac_end, negative, int_digits, frac_digits });
    }
    out
}

fn run_of_digits(chars: &[char], from: usize) -> usize {
    from + chars[from..].iter().take_while(|c| c.is_ascii_digit()).count()
}

/// `e5` / `E-5` right at `at`.
fn is_exponent(chars: &[char], at: usize) -> bool {
    if !matches!(chars.get(at), Some('e' | 'E')) {
        return false;
    }
    let digit_at = if matches!(chars.get(at + 1), Some('+' | '-')) { at + 2 } else { at + 1 };
    chars.get(digit_at).is_some_and(char::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(line: &str, col: usize, tenths: i64) -> Option<String> {
        let (range, text) = step_number(line, col..col, tenths)?;
        let chars: Vec<char> = line.chars().collect();
        Some(format!("{}{}{}", chars[..range.start].iter().collect::<String>(), text, chars[range.end..].iter().collect::<String>()))
    }

    #[test]
    fn steps_integers_and_crosses_zero() {
        assert_eq!(step("x = 41;", 5, STEP_ONE).as_deref(), Some("x = 42;"));
        assert_eq!(step("-1", 1, STEP_ONE).as_deref(), Some("0"));
        assert_eq!(step("0", 0, -STEP_ONE).as_deref(), Some("-1"));
        assert_eq!(step("5", 1, STEP_TEN).as_deref(), Some("15"));
        assert_eq!(step("5", 0, -STEP_TEN).as_deref(), Some("-5"));
    }

    #[test]
    fn decimals_keep_their_digit_count() {
        assert_eq!(step("0.9", 1, STEP_TENTH).as_deref(), Some("1.0"));
        assert_eq!(step("1.25", 0, STEP_TENTH).as_deref(), Some("1.35"));
        assert_eq!(step("1.5", 0, STEP_ONE).as_deref(), Some("2.5"));
        assert_eq!(step("5", 0, STEP_TENTH).as_deref(), Some("5.1"));
        assert_eq!(step("-0.5", 0, STEP_ONE).as_deref(), Some("0.5"));
        assert_eq!(step("0.05", 0, -STEP_TENTH).as_deref(), Some("-0.05"));
    }

    #[test]
    fn a_leading_dot_belongs_to_the_number() {
        assert_eq!(step(".5", 1, STEP_TENTH).as_deref(), Some("0.6"));
        assert_eq!(step("x = .25;", 5, -STEP_TENTH).as_deref(), Some("x = 0.15;"));
        assert_eq!(step("-.5", 2, STEP_ONE).as_deref(), Some("0.5"));
        assert_eq!(step("a.5", 2, STEP_ONE).as_deref(), Some("a.6"), "after a word the dot is member access, not part of the number");
        assert_eq!(step("1..5", 3, STEP_ONE).as_deref(), Some("1..6"), "a range operator is not a decimal point");
    }

    #[test]
    fn leading_zeros_keep_the_width() {
        assert_eq!(step("009", 1, STEP_ONE).as_deref(), Some("010"));
        assert_eq!(step("010", 0, -STEP_ONE).as_deref(), Some("009"));
        assert_eq!(step("-009", 0, STEP_ONE).as_deref(), Some("-008"));
        assert_eq!(step("099", 0, STEP_ONE).as_deref(), Some("100"));
    }

    #[test]
    fn hex_exponents_and_missing_numbers_are_left_alone() {
        assert_eq!(step("0x1F", 3, STEP_ONE), None);
        assert_eq!(step("0x1F", 0, STEP_ONE), None);
        assert_eq!(step("1e5", 0, STEP_ONE), None);
        assert_eq!(step("1e5", 2, STEP_ONE), None);
        assert_eq!(step("2.5E-3", 3, STEP_ONE), None);
        assert_eq!(step("no digits", 2, STEP_ONE), None);
        assert_eq!(step("", 0, STEP_ONE), None);
    }

    #[test]
    fn only_a_number_touching_the_cursor_changes() {
        assert_eq!(step("a1 b2", 4, STEP_ONE).as_deref(), Some("a1 b3"));
        assert_eq!(step("a1 b2", 3, STEP_ONE), None);
        assert_eq!(step("12 34", 2, STEP_ONE).as_deref(), Some("13 34"), "the end of a number touches it");
    }

    #[test]
    fn a_minus_after_a_word_is_a_subtraction() {
        assert_eq!(step("a-1", 2, STEP_ONE).as_deref(), Some("a-2"));
        assert_eq!(step("3-1", 2, -STEP_ONE).as_deref(), Some("3-0"));
        assert_eq!(step("x = -4", 5, STEP_ONE).as_deref(), Some("x = -3"));
    }

    #[test]
    fn unicode_text_and_line_end() {
        assert_eq!(step("şu 7 çay", 3, STEP_ONE).as_deref(), Some("şu 8 çay"));
        assert_eq!(step("öğün 99", 7, STEP_ONE).as_deref(), Some("öğün 100"));
    }

    #[test]
    fn huge_numbers_are_untouched() {
        assert_eq!(step("12345678901234567890", 3, STEP_ONE), None);
        assert_eq!(step("123456789012345678", 3, STEP_ONE).as_deref(), Some("123456789012345679"));
    }
}
