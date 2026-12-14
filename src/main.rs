fn main() {
    println!("{}", version_line());
}

/// The line that names the program and its version.
fn version_line() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_names_program_and_version() {
        let line = version_line();
        let version = line.strip_prefix("gage-connect ").unwrap();
        assert!(version.split('.').count() == 3, "{version}");
    }
}
