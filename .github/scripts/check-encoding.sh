#!/bin/sh
# I file letti da NSIS e da Windows PowerShell 5 con lettere accentate o
# simboli (…, «») devono avere il BOM UTF-8: senza, vengono letti nella
# codifica ANSI e «…» diventa «â€¦» nell'installer.
bad=0
for f in $(git ls-files '*.nsi' '*.nsh' '*.ps1' '*.psm1'); do
  if LC_ALL=C grep -q '[^ -~	]' "$f" && [ "$(head -c3 "$f" | od -An -tx1 | tr -d ' ')" != "efbbbf" ]; then
    echo "manca il BOM UTF-8: $f"; bad=1
  fi
done
exit $bad
