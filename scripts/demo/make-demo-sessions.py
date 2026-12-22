#!/usr/bin/env python3
"""Erfundene Claude- und Codex-Verläufe für AI Sessions und Work week."""

import json
import os
from datetime import datetime, timedelta, timezone
from pathlib import Path

HOME = Path("/home/demo")
CODE = HOME / "Code"


def write_log(path, records, modified):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as log:
        for record in records:
            print(json.dumps(record), file=log)
    # Die Verlaufsansicht sortiert nach mtime, die Woche nach den Ereignissen.
    os.utime(path, (modified, modified))


def main():
    if not Path("/.dockerenv").is_file() or any(
        os.environ.get(key) != str(HOME) for key in ("HOME", "DEMO_HOME")
    ):
        raise SystemExit("Nur im Docker-Demo-Container ausführen")
    # Nur in einem frischen Demo-Home schreiben, nie einen Verlauf ergänzen.
    (HOME / ".claude").mkdir()
    (HOME / ".codex").mkdir()
    # Die Arbeitswoche bietet Fortsetzen erst nach erfolgreicher Sperrprüfung an.
    (HOME / ".codex/thread-writer-locks").mkdir()

    now = datetime.now(timezone.utc)
    today = now.date()
    monday = today - timedelta(days=today.weekday())
    index = []

    def session(number, provider, repo, branch, title, prompt, answer, *spans):
        cwd = CODE / repo
        if not (cwd / ".git").exists():
            raise SystemExit(f"Demo-Repo fehlt: {cwd}")
        sid = f"00000000-0000-4000-8000-{number:012}"
        if provider == "Claude":
            path = HOME / ".claude/projects" / str(cwd).replace("/", "-") / f"{sid}.jsonl"
            records = [
                {"type": "custom-title", "customTitle": title},
                {"type": "last-prompt", "lastPrompt": prompt},
            ]
        else:
            day, start, _ = spans[0]
            name = f"rollout-{day}T{start.replace(':', '-')}-00-{sid}.jsonl"
            path = HOME / ".codex/sessions" / day.strftime("%Y/%m/%d") / name
            index.append({"id": sid, "thread_name": title})
            records = [{"type": "session_meta", "payload": {
                "id": sid, "source": "cli", "cwd": str(cwd), "git": {"branch": branch},
            }}]

        for day, start, end in spans:
            first = f"{day}T{start}:00Z"
            last = f"{day}T{end}:00Z"
            if provider == "Claude":
                records.extend([
                    {"type": "user", "timestamp": first, "cwd": str(cwd), "gitBranch": branch,
                     "message": {"content": prompt}},
                    {"type": "assistant", "timestamp": last,
                     "message": {"content": [{"type": "text", "text": answer}]}},
                ])
            else:
                records.extend([
                    {"type": "event_msg", "timestamp": first,
                     "payload": {"type": "user_message", "message": prompt}},
                    {"type": "event_msg", "timestamp": last,
                     "payload": {"type": "agent_message", "message": answer}},
                ])
        write_log(path, records, (now - timedelta(minutes=number * number * 6)).timestamp())

    # Der beim Öffnen ausgewählte Tag enthält parallele Arbeit und eine Pause.
    session(1, "Claude", "work/shop-backend", "feature/checkout-redesign",
            "SHOP-128 · Delivery estimates at checkout",
            "Show the earliest delivery date next to each shipping option.",
            "Each option now shows a delivery date. Orders placed after the cutoff roll over to the next business day.",
            (today, "09:00", "10:30"))
    session(2, "Codex", "web-frontend", "feature/dark-mode",
            "SHOP-128 · Checkout summary in dark mode",
            "Check the contrast of the order total and delivery labels.",
            "I adjusted both labels and added a dark theme snapshot for the checkout summary.",
            (today, "09:45", "11:00"))
    session(3, "Claude", "mobile-app", "release/2.4",
            "SHOP-128 · Offline order details",
            "Keep the last delivery estimate visible when the device goes offline.",
            "The order cache now includes the estimate and its last update time.",
            (today, "11:30", "12:15"))
    session(4, "Codex", "payment-service", "fix/webhook-retry",
            "PAY-42 · Retry failed webhooks",
            "Cover retries after a timeout and stop after the third attempt.",
            "Added tests for a successful retry and three consecutive timeouts.",
            (today, "14:15", "15:30"))

    # Eine vollständige Beispielwoche, auch wenn am Montag aufgenommen wird.
    others = [monday + timedelta(days=i) for i in range(5) if i != today.weekday()]
    session(5, "Claude", "review/shop-backend-mr-134", "feature/region-prices",
            "SHOP-134 · Regional prices",
            "Review the fallback when a region has no price list.",
            "The default list is used only when no regional override exists.",
            (others[0], "09:30", "11:45"), (others[2], "14:00", "15:30"))
    session(6, "Codex", "docs-site", "develop",
            "SHOP-128 · Shipping guide",
            "Document the shipping cutoff with an example for Friday orders.",
            "The guide now includes a Friday order and its Monday dispatch date.",
            (others[0], "13:45", "15:00"), (others[3], "10:00", "11:15"))
    session(7, "Claude", "mobile-app", "feature/offline-orders",
            "MOB-81 · Refresh cached orders",
            "Update cached orders when the network reconnects.",
            "The app refreshes the order list once per reconnect.",
            (others[1], "08:30", "10:45"), (others[3], "13:45", "16:30"))
    session(8, "Codex", "web-frontend", "feature/date-picker",
            "WEB-73 · Keyboard navigation",
            "Make the date picker accessible with the arrow keys.",
            "Arrow keys now move the selection by one day or one week.",
            (others[1], "12:30", "15:10"), (others[2], "09:15", "12:15"))
    write_log(HOME / ".codex/session_index.jsonl", index, now.timestamp())


if __name__ == "__main__":
    main()
