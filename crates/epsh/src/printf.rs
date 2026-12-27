//! The numbers and the widths of the `printf` builtin.

/// The longest field that `printf` pads a value to. A slip of the finger must not take all memory.
pub(crate) const FIELD_MOST: usize = 1 << 24;

/// Reads a width or a precision, which `*` takes from the next argument. The second value is that argument where it is
/// no number.
pub(crate) fn count<'a>(format: &[char], at: &mut usize, args: &'a [String], arg_idx: &mut usize) -> (Option<i64>, Option<&'a str>) {
    if format.get(*at) == Some(&'*') {
        *at += 1;
        let text = args.get(*arg_idx).map_or("", String::as_str);
        *arg_idx += 1;
        let (number, whole) = number(text, 'd');
        let count = match number {
            Number::Whole(count) => i64::try_from(count).ok(),
            Number::Float(_) => None,
        };
        return (count, (!whole).then_some(text));
    }
    let digits: String = format[*at..].iter().take_while(|digit| digit.is_ascii_digit()).collect();
    *at += digits.len();
    (if digits.is_empty() { None } else { Some(digits.parse().unwrap_or(i64::MAX)) }, None)
}

pub(crate) enum Number {
    Whole(i128),
    Float(f64),
}

/// The number that a conversion prints for an argument, and whether all of the
/// argument was one. `'A` is the code of the character.
pub(crate) fn number(text: &str, conv: char) -> (Number, bool) {
    let float = matches!(conv, 'e' | 'E' | 'f' | 'F' | 'g' | 'G');
    let as_wanted = |value: i128| if float { Number::Float(value as f64) } else { Number::Whole(value) };
    let text = text.trim_start();
    if text.is_empty() {
        return (as_wanted(0), true);
    }
    if let Some(quoted) = text.strip_prefix(['\'', '"']) {
        return (as_wanted(quoted.chars().next().map_or(0, |ch| i128::from(u32::from(ch)))), true);
    }
    if float && let Ok(value) = text.parse::<f64>() {
        return (Number::Float(value), true);
    }
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (radix, digits) = if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        (16, hex)
    } else if digits.len() > 1 && digits.starts_with('0') && !float {
        (8, digits)
    } else {
        (10, digits)
    };
    if float && radix == 10 {
        // The longest start of the text that is a number.
        let value = (1..text.len()).rev().filter(|end| text.is_char_boundary(*end)).find_map(|end| text[..end].parse::<f64>().ok());
        return (Number::Float(value.unwrap_or(0.0)), false);
    }
    let count = digits.bytes().take_while(|digit| char::from(*digit).is_digit(radix)).count();
    let value = i128::from_str_radix(&digits[..count], radix).unwrap_or(if count == 0 { 0 } else { i128::MAX });
    let value = if negative { -value } else { value };
    let fits = if matches!(conv, 'd' | 'i') {
        value.clamp(i128::from(i64::MIN), i128::from(i64::MAX))
    } else {
        value.clamp(i128::from(i64::MIN), i128::from(u64::MAX))
    };
    (as_wanted(fits), count > 0 && count == digits.len() && fits == value)
}

impl Number {
    pub(crate) fn format(&self, flags: &str, width: usize, precision: Option<usize>, conv: char) -> String {
        let mut template = format!("%{flags}*.*");
        if matches!(self, Self::Whole(_)) {
            template.push_str("ll");
        }
        template.push(conv);
        let template = std::ffi::CString::new(template).expect("a format of flags and letters has no NUL");
        let limit = |count: usize| i32::try_from(count).unwrap_or(i32::MAX / 2);
        let width = limit(width);
        // A negative precision counts as none.
        let precision = precision.map_or(-1, limit);
        let print = |buffer: &mut [u8]| {
            // SAFETY: the template holds only flags, a width and a precision that are both passed as ints, and one
            // conversion of the type that is passed. The buffer is as long as is said.
            unsafe {
                match self {
                    Self::Whole(value) => libc::snprintf(buffer.as_mut_ptr().cast(), buffer.len(), template.as_ptr(), width, precision, *value as libc::c_longlong),
                    Self::Float(value) => libc::snprintf(buffer.as_mut_ptr().cast(), buffer.len(), template.as_ptr(), width, precision, *value),
                }
            }
        };
        let mut buffer = vec![0; 64];
        let needed = usize::try_from(print(&mut buffer)).unwrap_or(0);
        if needed >= buffer.len() {
            buffer.resize(needed + 1, 0);
            print(&mut buffer);
        }
        buffer.truncate(needed);
        // Digits, signs, spaces, `inf` and `nan`.
        String::from_utf8_lossy(&buffer).into_owned()
    }
}
