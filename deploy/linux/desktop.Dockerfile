# Sestaví balíčky .deb a .rpm s oknem i příkazem `dropcord` pro oba běžné procesory.
# Běží v Ubuntu 22.04, Debianu 12, Fedoře, openSUSE a novějších.
#
#   docker build -f deploy/linux/desktop.Dockerfile --output dist/linux .
#   docker build -f deploy/linux/desktop.Dockerfile --target check .
#
# Obrazy jsou připnuté otiskem. Novější ukáže `docker buildx imagetools inspect <obraz>`.

# Systémové knihovny pro cílový procesor. Nejstarší podporovaný systém určuje, kde program poběží.
# Na cizím procesoru se jen instalují balíčky, překládá se vždy naplno.
FROM --platform=linux/amd64 ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f AS x86_64
RUN apt-get update && apt-get install -y --no-install-recommends libc6-dev libgcc-11-dev libwebkit2gtk-4.1-dev
FROM --platform=linux/arm64 ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f AS aarch64
RUN apt-get update && apt-get install -y --no-install-recommends libc6-dev libgcc-11-dev libwebkit2gtk-4.1-dev

FROM rust:1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS source
RUN apt-get update && apt-get install -y --no-install-recommends clang lld nodejs pkg-config rpm \
    && rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu && rustup component add clippy
ENV CARGO_HOME=/cache/cargo CARGO_TARGET_DIR=/cache/target PKG_CONFIG_ALLOW_CROSS=1
WORKDIR /src
COPY . .

FROM source AS check
RUN --mount=type=cache,id=desktop,target=/cache \
    --mount=from=x86_64,target=/sysroot/x86_64,rw --mount=from=aarch64,target=/sysroot/aarch64,rw \
    sh deploy/linux/desktop.sh clippy

FROM source AS build
RUN --mount=type=cache,id=desktop,target=/cache \
    --mount=from=x86_64,target=/sysroot/x86_64,rw --mount=from=aarch64,target=/sysroot/aarch64,rw \
    sh deploy/linux/desktop.sh build

FROM scratch
COPY --from=build /out/ /
