//! Writes or checks `vectors/v0.json`, the golden frames of page-tunnel/0 (contract:
//! "Vectors"). The list itself is `page_tunnel::vectors::golden`.
//!
//!   cargo run -p page-tunnel --example gen-vectors            # write the file
//!   cargo run -p page-tunnel --example gen-vectors -- --check # exit 1 when the file drifted

use std::path::Path;

use page_tunnel::vectors;

fn main() {
    let path = vectors::v0_path();
    if std::env::args().any(|arg| arg == "--check") {
        match check(&path) {
            Ok(cases) => println!("{} up to date ({cases} cases)", path.display()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let golden = vectors::golden();
    let cases = golden.cases.len();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    }
    std::fs::write(&path, vectors::render(&golden)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    println!("wrote {} ({cases} cases)", path.display());
}

fn check(path: &Path) -> Result<usize, String> {
    vectors::check(path)?;
    Ok(vectors::golden().cases.len())
}