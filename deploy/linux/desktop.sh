#!/bin/sh
# Pouští ho desktop.Dockerfile: `clippy` kód zkontroluje, `build` vytvoří balíčky v /out.
set -eu
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
for cpu in x86_64 aarch64; do
    target=$cpu-unknown-linux-gnu
    root=/sysroot/$cpu
    # Odkazy s celou cestou by vedly do systému, ve kterém se překládá.
    find $root/usr/lib* -lname '/*' | while read -r link; do ln -sfnr "$root$(readlink "$link")" "$link"; done
    # Stejný postup pro cizí i vlastní procesor: clang a lld proti knihovnám cílového systému.
    env=$(echo $target | tr a-z- A-Z_)
    export "CC_$(echo $target | tr - _)=clang" "CFLAGS_$(echo $target | tr - _)=--sysroot=$root" \
        "CARGO_TARGET_${env}_LINKER=clang" \
        "CARGO_TARGET_${env}_RUSTFLAGS=-Clink-arg=--target=$target -Clink-arg=--sysroot=$root -Clink-arg=-fuse-ld=lld" \
        PKG_CONFIG_SYSROOT_DIR=$root \
        PKG_CONFIG_LIBDIR=$root/usr/lib/$cpu-linux-gnu/pkgconfig:$root/usr/share/pkgconfig
    if [ "$1" = clippy ]; then
        cargo clippy -j 6 --locked -p dropcord-desktop --all-targets --target $target -- -D warnings
        continue
    fi
    cargo build -j 6 --locked --release -p dropcord-cli -p dropcord-desktop --target $target

    deb=$([ $cpu = x86_64 ] && echo amd64 || echo arm64)
    dir=/tmp/$deb
    install -Dm755 -t $dir/usr/bin "$CARGO_TARGET_DIR/$target/release/dropcord" "$CARGO_TARGET_DIR/$target/release/dropcord-desktop"
    install -Dm644 -t $dir/usr/share/applications deploy/linux/dropcord-desktop.desktop
    install -Dm644 crates/dropcord-desktop/icons/icon.png $dir/usr/share/icons/hicolor/512x512/apps/dropcord-desktop.png
    install -Dm644 LICENSE $dir/usr/share/doc/dropcord/copyright
    node tools/licenses.mjs $target $dir/usr/share/doc/dropcord/THIRD-PARTY-LICENSES.txt
    install -d $dir/DEBIAN
    cat >$dir/DEBIAN/control <<END
Package: dropcord
Version: $version
Architecture: $deb
Maintainer: Dropcord <https://dropcord.localinference.eu>
Homepage: https://dropcord.localinference.eu
Section: net
Priority: optional
Installed-Size: $(du -sk $dir/usr | cut -f1)
Depends: libc6 (>= 2.35), libwebkit2gtk-4.1-0, libayatana-appindicator3-1
Recommends: xdg-utils
Description: Share your local AI model with your devices and friends
 The window shares a model that runs on this computer, or connects to one
 that somebody shares with you. The dropcord command does the same in a terminal.
END
    mkdir -p /out
    dpkg-deb --root-owner-group -Zxz --build $dir /out/dropcord_${version}_$deb.deb

    # Fedora a openSUSE. Knihovny, se kterými je program slinkovaný, najde rpmbuild sám a vyžaduje
    # je podle názvu souboru, protože balíčky se v obou systémech jmenují jinak.
    rm -rf $dir/DEBIAN
    cat >/tmp/dropcord.spec <<END
Name: dropcord
Version: $version
Release: 1
Summary: Share your local AI model with your devices and friends
License: MIT
URL: https://dropcord.localinference.eu
Requires: libayatana-appindicator3.so.1()(64bit)
Recommends: xdg-utils
%description
The window shares a model that runs on this computer, or connects to one
that somebody shares with you. The dropcord command does the same in a terminal.
%install
mkdir -p %{buildroot}
cp -a $dir/usr %{buildroot}/
%files
%defattr(-,root,root)
/usr/bin/dropcord
/usr/bin/dropcord-desktop
/usr/share/applications/dropcord-desktop.desktop
/usr/share/icons/hicolor/512x512/apps/dropcord-desktop.png
%doc /usr/share/doc/dropcord
END
    rpmbuild -bb --quiet --target $cpu-linux \
        --define "_rpmdir /out" --define "_rpmfilename dropcord-$version.$cpu.rpm" \
        --define "__os_install_post %{nil}" --define "debug_package %{nil}" \
        --define "_binary_payload w9.xzdio" --define "_build_id_links none" \
        /tmp/dropcord.spec
done
