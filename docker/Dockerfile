# LanUSB server in un container (NAS, Unraid, TrueNAS, Proxmox, Raspberry Pi).
# Costruzione dalla cartella principale del progetto:
#   docker compose -f docker/compose.yaml up -d --build
FROM rust:1-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p lanusb --bin lanusb

FROM debian:trixie-slim
# usbip: demone e comandi USB/IP; kmod: modprobe dei moduli del kernel
# (da /lib/modules dell'host); hwdata: nomi dei dispositivi.
RUN apt-get update \
    && apt-get install -y --no-install-recommends usbip kmod hwdata usbutils ca-certificates procps \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/lanusb /usr/bin/lanusb
COPY docker/entrypoint.sh /usr/local/bin/lanusb-entrypoint
RUN chmod 0755 /usr/local/bin/lanusb-entrypoint
# Impostazioni dei dispositivi, identità del server e abbinamenti.
VOLUME ["/var/lib/lanusb", "/etc/lanusb"]
EXPOSE 7340/tcp 7341/udp 7343/tcp 3240/tcp
ENTRYPOINT ["/usr/local/bin/lanusb-entrypoint"]
