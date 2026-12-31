/// `circuitcraft [project folder]`
fn main() -> Result<(), String> {
    cc_app::run(std::env::args_os().nth(1).map(Into::into))
}
