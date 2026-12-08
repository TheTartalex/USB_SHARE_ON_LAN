//! `lanusbw`: lo stesso programma di `lanusb`, senza finestra del terminale
//! su Windows. Lo usano le attività pianificate (servizio, agente) e le
//! icone delle App remote.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../main.rs"]
mod cli;

fn main() -> anyhow::Result<()> {
    cli::main()
}
