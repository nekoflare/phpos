#![allow(dead_code)]
mod cli;
mod codegen;
mod ir;
mod lexer;
mod parser;
mod runtime;
mod semantics;
mod types;

use cli::Cli;
use clap::Parser;

fn main() -> miette::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    cli.execute()
}
