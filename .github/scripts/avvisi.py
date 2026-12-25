#!/usr/bin/env python3
"""Cerca nelle librerie di Cargo.lock gli avvisi di sicurezza pubblicati (osv.dev).

Manda solo nomi e versioni delle librerie pubbliche. Esce con 1 se c'è un
avviso nuovo; quelli già valutati stanno in NOTI, con il motivo.
"""
import json
import pathlib
import re
import sys
import urllib.request

NOTI = {
    "RUSTSEC-2026-0543": "chrono non è più mantenuta: la usa solo dav-server, per le date dei dischi di rete",
    "RUSTSEC-2026-0192": "ttf-parser non è più mantenuta: legge solo i due caratteri che includiamo noi",
    "RUSTSEC-2026-0253": "lru: serve una chiave che va in errore mentre si libera, e quelle di dav-server non lo fanno",
}

lock = (pathlib.Path(__file__).parents[2] / "Cargo.lock").read_text()
libs = re.findall(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"\nsource = "registry', lock)
ask = {"queries": [{"package": {"name": n, "ecosystem": "crates.io"}, "version": v} for n, v in libs]}
req = urllib.request.Request("https://api.osv.dev/v1/querybatch", json.dumps(ask).encode(), {"content-type": "application/json"})
with urllib.request.urlopen(req, timeout=60) as r:
    res = json.load(r)["results"]
new = 0
for (n, v), x in zip(libs, res):
    for a in x.get("vulns", []):
        why = NOTI.get(a["id"])
        new += why is None
        print(f"{'nota ' if why else 'NUOVO'} {n} {v}: https://osv.dev/{a['id']}" + (f" ({why})" if why else ""))
print(f"{len(libs)} librerie controllate, {new} avvisi nuovi")
sys.exit(new > 0)
