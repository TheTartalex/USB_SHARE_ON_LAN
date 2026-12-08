# LanUSB

Condivisione in rete locale di dispositivi USB (stampanti DNP / Epson SL-D800,
webcam, scanner, fotocamere) tra postazioni Windows 11 e Mac, con passaggio
automatico tra postazioni e uso contemporaneo dove il tipo di dispositivo lo
consente.

- [Architettura](docs/ARCHITETTURA.md)
- [Piano di avanzamento, verifiche e test](docs/PIANO.md)

Stato: Fase 1 in corso: nucleo, servizio server e riga di comando funzionanti con dispositivi simulati.

## Struttura

- `crates/lanusb-core`: arbitro dei passaggi automatici, impostazioni per
  dispositivo, riconoscimento dei dispositivi, backend USB/IP (Windows
  usbipd-win, Debian 13, client usbip-win2), sonde di attività, code di
  stampa (Windows/CUPS), pianificatore dei flussi video.
- `crates/lanusb`: servizio server con API HTTP, client e riga di comando.
- `packaging/debian`: servizi systemd per Debian 13.

## Prova rapida (dispositivi simulati)

```sh
cargo run -- server --backend mock --bind 127.0.0.1:7340 --data-dir ./demo
cargo run -- devices
cargo run -- use V700 --name Banco-1 --mock-client
cargo run -- settings DS620 --mode shared --printer-queue "DNP DS620"
cargo test
```

Build per Windows da Linux: `cargo build --release --target x86_64-pc-windows-gnu`.
