#!/usr/bin/env python3
"""
CuraHash — Open-Source Discord Webhook Notifier
Reads CURAHASH_DISCORD_WEBHOOK from the environment (never hardcoded).
Posts live network status on startup, alerts on strong molecular discoveries
(affinity <= -7.5 kcal/mol), and sends a clean network summary every 30 min.
"""
import json, os, time, urllib.request

WEBHOOK = os.environ.get("CURAHASH_DISCORD_WEBHOOK", "").strip()
NODE_URL = os.environ.get("CURAHASH_NODE_URL", "http://127.0.0.1:8352").rstrip("/")
PUBLIC_URL = os.environ.get("CURAHASH_PUBLIC_URL", "https://curahash.94.104.195.130.sslip.io").rstrip("/")
STRONG_HIT_KCAL = float(os.environ.get("CURAHASH_HIT_THRESHOLD", "-7.5"))

if not WEBHOOK:
    raise SystemExit("CURAHASH_DISCORD_WEBHOOK environment variable is required")


def post_embed(title: str, description: str, color: int, fields: list):
    payload = {
        "username": "CuraHash Bot",
        "embeds": [{
            "title": title,
            "description": description,
            "color": color,
            "fields": fields,
            "footer": {"text": "CuraHash (CURA) — Open-Source BioTech PoUW"},
        }],
    }
    req = urllib.request.Request(
        WEBHOOK,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json", "User-Agent": "CuraHash-DiscordBot/0.9"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=12) as resp:
        return resp.status


def fetch_json(path: str):
    with urllib.request.urlopen(NODE_URL + path, timeout=10) as r:
        return json.loads(r.read().decode("utf-8"))


def fmt_rate(n: float) -> str:
    if n >= 1e6:
        return f"{n/1e6:.2f} M mol/s"
    if n >= 1e3:
        return f"{n/1e3:.1f} k mol/s"
    return f"{int(n)} mol/s"


def send_status(prefix: str = "CuraHash Testnet — En Ligne"):
    info = fetch_json("/api/info")
    wk = fetch_json("/api/pool/workers")
    cert = fetch_json("/api/certified")
    now = time.time()
    active = [w for w in wk.get("workers", []) if (now - w.get("last_seen", 0)) < 180]
    total_rate = sum(w.get("reported_hashrate_lps", 0) for w in active)
    fields = [
        {"name": "Bloc actuel", "value": f"#{info.get('height', 0)}", "inline": True},
        {"name": "Vitesse Pool", "value": fmt_rate(total_rate), "inline": True},
        {"name": "Workers actifs", "value": f"{len(active)}", "inline": True},
        {"name": "Molécules certifiées 3D", "value": f"{cert.get('lab_certified', 0)} / {cert.get('count', 0)} (Vina 1.2.7)", "inline": True},
        {"name": "Liens directs", "value": f"[Accueil]({PUBLIC_URL}/) · [Pool]({PUBLIC_URL}/pool) · [Explorer]({PUBLIC_URL}/explorer) · [Science]({PUBLIC_URL}/science) · [Wallet]({PUBLIC_URL}/wallet)", "inline": False},
    ]
    return post_embed(prefix, "Criblage moléculaire 3D déterministe actif en continu sur le réseau CuraHash.", 0x0D9488, fields)


def main():
    status = send_status("CuraHash Bot connecté — Testnet en direct")
    print(f"[discord] startup embed sent HTTP {status}", flush=True)
    last_height = fetch_json("/api/info").get("height", 0)
    last_summary = time.time()

    while True:
        time.sleep(20)
        try:
            blks = fetch_json("/api/blocks?limit=5").get("blocks", [])
            for b in reversed(blks):
                h = b.get("height", 0)
                if h <= last_height:
                    continue
                last_height = h
                aff = float(b.get("affinity_kcal", 0.0))
                if aff <= STRONG_HIT_KCAL:
                    fields = [
                        {"name": "Bloc", "value": f"#{h}", "inline": True},
                        {"name": "Cible", "value": str(b.get("target_id", "--")), "inline": True},
                        {"name": "Affinité PoUW", "value": f"{aff:.3f} kcal/mol", "inline": True},
                        {"name": "Formule / SMILES", "value": f"`{str(b.get('formula', ''))[:140]}`", "inline": False},
                        {"name": "Liens", "value": f"[Explorer]({PUBLIC_URL}/explorer) · [Portail Science]({PUBLIC_URL}/science)", "inline": False},
                    ]
                    post_embed("Nouveau candidat moléculaire fort détecté !", f"Découvert au bloc **#{h}**.", 0x0284C7, fields)
                    print(f"[discord] posted strong hit block #{h} ({aff:.3f} kcal/mol)", flush=True)
            if time.time() - last_summary >= 1800:
                send_status("Point Réseau CuraHash (30 min)")
                last_summary = time.time()
                print("[discord] posted 30m summary", flush=True)
        except Exception as e:
            print(f"[discord] loop error: {e}", flush=True)


if __name__ == "__main__":
    main()
