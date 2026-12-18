//! preview_tool: the program of lookin::tools::preview_tool (built by make)

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    std::process::ExitCode::from(lookin::tools::preview_tool::main(&args) as u8)
}
