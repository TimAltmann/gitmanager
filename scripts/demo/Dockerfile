# Aufnahme-Umgebung für Screenshots und Videos (scripts/demo/record.sh):
# Eigenes Image ohne Quellbaum, lokale Konfiguration oder Cargo-Cache.
FROM rust:bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
      git python3 xvfb xdotool ffmpeg x11-utils imagemagick \
      libgl1 libgl1-mesa-dri libegl1 libxkbcommon-x11-0 libxcursor1 libxrandr2 libxi6 \
    && rm -rf /var/lib/apt/lists/*
