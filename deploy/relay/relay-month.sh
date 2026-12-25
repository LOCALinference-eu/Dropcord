#!/bin/sh
# Měsíční strop přenesených dat celého serveru. Po jeho překročení se do konce měsíce
# všechna spojení zpomalí na 100 kB/s na adresu. Spouští relay-month.timer.
set -eu
LIMIT_GB=2000
card=$(ip -4 route show default | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -1)
used=$(vnstat -i "$card" --oneline b | cut -d';' -f11)
case $used in
	'' | *[!0-9]*) echo "vnstat has no data yet" >&2; exit 0 ;;
esac
used=$((used / 1000000000))
rm -f /run/relay-slowed
nft flush chain inet guard month_in
nft flush chain inet guard month_out
if [ "$used" -ge "$LIMIT_GB" ]; then
	nft add rule inet guard month_in goto slow_in
	nft add rule inet guard month_out goto slow_out
	touch /run/relay-slowed
	echo "cap reached: $used of $LIMIT_GB GB, the relay is slowed down"
fi
