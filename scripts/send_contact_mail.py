#!/usr/bin/env python3
import json, sys, urllib.request
from pathlib import Path

def load_env(path):
    env = {}
    p = Path(path)
    if p.exists():
        for line in p.read_text().splitlines():
            line = line.strip()
            if line and not line.startswith("#") and "=" in line:
                k, v = line.split("=", 1)
                env[k.strip()] = v.strip()
    return env

def main():
    raw = sys.stdin.read().strip()
    if not raw:
        return
    data = json.loads(raw)
    name = str(data.get("name", "")).strip()[:120]
    sender = str(data.get("email", "")).strip()[:160]
    org = str(data.get("organization", "")).strip()[:120]
    subject = str(data.get("subject", "General")).strip()[:120]
    message = str(data.get("message", "")).strip()[:3500]

    mail_env = load_env("/var/lib/curahash/contact_mail.env")
    disc_env = load_env("/var/lib/curahash/discord_studio.env")
    tok = disc_env.get("DISCORD_BOT_TOKEN", "").strip()
    founder_uid = mail_env.get("DISCORD_FOUNDER_ID", "845245782038151229").strip()
    if tok and founder_uid:
        try:
            hdr = {
                "Authorization": f"Bot {tok}",
                "User-Agent": "CuraHashContact/1.0",
                "Content-Type": "application/json",
            }
            req1 = urllib.request.Request(
                "https://discord.com/api/v10/users/@me/channels",
                data=json.dumps({"recipient_id": founder_uid}).encode(),
                headers=hdr,
                method="POST",
            )
            dm = json.loads(urllib.request.urlopen(req1, timeout=10).read().decode())
            dm_id = dm["id"]
            fields = [
                {"name": "Nom", "value": name or "—", "inline": True},
                {"name": "Email", "value": sender or "—", "inline": True},
            ]
            if org:
                fields.append({"name": "Labo / Organisation", "value": org, "inline": True})
            fields.append({"name": "Boîte Privée", "value": "https://curahash.be/inbox", "inline": False})
            payload = {
                "embeds": [{
                    "title": f"📩 Nouveau message privé — {subject}",
                    "description": message[:3200],
                    "color": 0x06B6D4,
                    "fields": fields,
                    "footer": {"text": "CuraHash Private Inbox (curahash.be/inbox)"},
                }]
            }
            req2 = urllib.request.Request(
                f"https://discord.com/api/v10/channels/{dm_id}/messages",
                data=json.dumps(payload).encode(),
                headers=hdr,
                method="POST",
            )
            urllib.request.urlopen(req2, timeout=10).read()
        except Exception as e:
            sys.stderr.write(f"Discord DM error: {e}\n")

if __name__ == "__main__":
    main()
