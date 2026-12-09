use std::fmt::{Arguments, Write};

/// Append formatted text without building an intermediate `String`.
pub trait PushFormat {
    fn push_format(&mut self, args: Arguments<'_>);
}

impl PushFormat for String {
    fn push_format(&mut self, args: Arguments<'_>) {
        self.write_fmt(args)
            .expect("writing into a String cannot fail");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_formatted_text() {
        let mut value = String::from("a");
        value.push_format(format_args!("{}-{}", 2, "b"));
        assert_eq!(value, "a2-b");
    }
}
