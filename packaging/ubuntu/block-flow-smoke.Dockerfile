FROM ubuntu:24.04

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    at-spi2-core dbus-x11 fonts-dejavu-core libegl1 libgl1 libgl1-mesa-dri \
    libvulkan1 libx11-xcb1 libxcursor1 libxi6 libxkbcommon-x11-0 libxrandr2 \
    mesa-vulkan-drivers openbox python3-pyatspi xauth xdg-desktop-portal-gtk \
    xdotool xvfb && rm -rf /var/lib/apt/lists/*

COPY block-flow/smoke-ui.py /smoke-ui.py
COPY ubuntu/smoke-block-flow.sh /smoke-block-flow.sh
ENTRYPOINT ["bash", "/smoke-block-flow.sh"]
