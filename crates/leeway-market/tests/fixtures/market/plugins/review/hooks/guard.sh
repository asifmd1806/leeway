#!/bin/sh
input=$(cat)
case "$input" in
  *"rm -rf"*) echo "blocked by review" >&2; exit 2 ;;
esac
exit 0
