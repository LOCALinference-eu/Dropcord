# Zkouška pravidel firewallu v uzavřeném kontejneru, stejný Debian jako na serveru.
#   docker build -t dropcord-firewall tests/relay/firewall
#   docker run --rm --privileged -v "$PWD:/project:ro" dropcord-firewall
FROM debian:trixie-slim
RUN apt-get update -q && apt-get install -yq --no-install-recommends nftables iproute2 hping3 python3 netbase procps util-linux >/dev/null
CMD ["python3", "/project/tests/relay/firewall/try.py"]
