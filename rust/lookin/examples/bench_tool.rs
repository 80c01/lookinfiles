//! bench_tool: the program of lookin::tools::bench_tool (built by make)

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    std::process::ExitCode::from(lookin::tools::bench_tool::main(&args) as u8)
}
