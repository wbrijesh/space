//! `Space`: the desktop app's executable. Everything is in the `space_app` library (`lib.rs`), so
//! benchmarks (`benches/`) can open the real window too.

fn main() -> anyhow::Result<()> {
    space_app::main()
}
