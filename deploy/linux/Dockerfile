# Sestaví `dropcord` pro servery s Linuxem na obou běžných procesorech. Program nepotřebuje
# žádné systémové knihovny, takže běží v každé distribuci.
#
#   docker build -f deploy/linux/Dockerfile --output dist/linux .
#   docker build -f deploy/linux/Dockerfile --target test .
FROM rust:1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS source
RUN dpkg --add-architecture amd64 && dpkg --add-architecture arm64 && apt-get update \
    && apt-get install -y --no-install-recommends clang lld nodejs musl-dev:amd64 musl-dev:arm64 \
    && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
# Překlad je pro cizí i vlastní procesor stejný, proto všude clang a lld.
ENV CC_x86_64_unknown_linux_musl=clang CC_aarch64_unknown_linux_musl=clang \
    CFLAGS_x86_64_unknown_linux_musl="-isystem /usr/include/x86_64-linux-musl" \
    CFLAGS_aarch64_unknown_linux_musl="-isystem /usr/include/aarch64-linux-musl" \
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
    CARGO_HOME=/cache/cargo CARGO_TARGET_DIR=/cache/target
WORKDIR /src
COPY . .

FROM source AS test
RUN --mount=type=cache,target=/cache CARGO_TARGET_DIR=/cache/test cargo test --locked -p dropcord-core -p dropcord-cli

FROM source AS build
RUN --mount=type=cache,target=/cache set -e; \
    for cpu in x86_64 aarch64; do \
        target=$cpu-unknown-linux-musl; \
        cargo build --locked --release -p dropcord-cli --target $target; \
        mkdir -p /out/dropcord-linux-$cpu; \
        cp $CARGO_TARGET_DIR/$target/release/dropcord LICENSE deploy/linux/dropcord.service /out/dropcord-linux-$cpu/; \
        chmod 644 /out/dropcord-linux-$cpu/LICENSE /out/dropcord-linux-$cpu/dropcord.service; \
        node tools/licenses.mjs $target /out/dropcord-linux-$cpu/THIRD-PARTY-LICENSES.txt dropcord-cli; \
        tar -C /out -czf /out/dropcord-linux-$cpu.tar.gz dropcord-linux-$cpu; \
        rm -r /out/dropcord-linux-$cpu; \
    done

FROM scratch
COPY --from=build /out/ /
