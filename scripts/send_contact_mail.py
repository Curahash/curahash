#!/usr/bin/env python3
import json, os, smtplib, sys, urllib.request
from email.message import EmailMessage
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
    subject = str(data.get("subject", "General")).strip()[:120]
    message = str(data.get("message", "")).strip()[:4000]

    mail_env = load_env("/var/lib/curahash/contact_mail.env")
    to_addr = mail_env.get("CURAHASH_CONTACT_TO", "").strip()
    smtp_pass = mail_env.get("SMTP_APP_PASSWORD", "").strip()

    if to_addr and smtp_pass:
        try:
            msg = EmailMessage()
            msg["Subject"] = f"[CuraHash Contact] {subject} — {name}"
            msg["From"] = to_addr
            msg["To"] = to_addr
            if "@" in sender:
                msg["Reply-To"] = sender
            msg.set_content(f"Nom: {name}\nEmail: {sender}\nSujet: {subject}\n\nMessage:\n{message}\n")
            with smtplib.SMTP_SSL("smtp.gmail.com", 465, timeout=15) as s:
                s.login(to_addr, smtp_pass)
                s.send_message(msg)
        except Exception as e:
            sys.stderr.write(f"SMTP error: {e}\n")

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
            payload = {
                "embeds": [{
                    "title": f"📩 Nouveau message Contact — {subject}",
                    "description": message[:3500],
                    "color": 0x06B6D4,
                    "fields": [
                        {"name": "Nom", "value": name or "—", "inline": True},
                        {"name": "Email", "value": sender or "—", "inline": True},
                    ],
                    "footer": {"text": "CuraHash Web Contact Form"},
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
