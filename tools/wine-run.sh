#!/bin/sh
# Runs a Windows build under Wine on a virtual screen (development on Linux only). A clean environment: Wine can abort on a crowded one.
d="${DISPLAY:-:99}"
DISPLAY="$d" xdpyinfo >/dev/null 2>&1 || { Xvfb "$d" -screen 0 1600x1000x24 >/dev/null 2>&1 & sleep 1; }
unset TMPDIR
exec env -i HOME="$HOME" PATH="$PATH" DISPLAY="$d" LANG=C.UTF-8 WINEDEBUG="${WINEDEBUG:--all}" WINEPREFIX="${WINEPREFIX:-$HOME/.wine}" \
  RUNE_ASSETS="${RUNE_ASSETS:-}" RUNE_DATA="${RUNE_DATA:-}" RUNE_PIPE="${RUNE_PIPE:-}" RUNE_FAKE="${RUNE_FAKE:-}" ${RUNE_VIEW:+RUNE_VIEW="$RUNE_VIEW"} ${RUNE_TEST_OUT:+RUNE_TEST_OUT="$RUNE_TEST_OUT"} ${RUNE_DEMO_LANG:+RUNE_DEMO_LANG="$RUNE_DEMO_LANG"} ${RUNE_DEMO_PICTURE:+RUNE_DEMO_PICTURE="$RUNE_DEMO_PICTURE"} ${RUNE_SHARE:+RUNE_SHARE="$RUNE_SHARE"} ${RUNE_UPDATE_KEYS:+RUNE_UPDATE_KEYS="$RUNE_UPDATE_KEYS"} ${RUNE_UPDATE_SITE:+RUNE_UPDATE_SITE="$RUNE_UPDATE_SITE"} ${RUNE_LIVE:+RUNE_LIVE="$RUNE_LIVE"} ${RUNE_DEMO:+RUNE_DEMO="$RUNE_DEMO"} wine "$@"
