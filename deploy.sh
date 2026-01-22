#!/bin/bash
ssh jnylen@192.168.2.230 "systemctl --user stop enju"
ssh jnylen@192.168.2.230 "systemctl --user stop suzuka"
scp target/x86_64-unknown-linux-gnu/release/enju jnylen@192.168.2.230:
scp target/x86_64-unknown-linux-gnu/release/migrate_pg_users jnylen@192.168.2.230:
scp target/x86_64-unknown-linux-gnu/release/migrate_bans jnylen@192.168.2.230:
scp target/x86_64-unknown-linux-gnu/release/migrate_pg_quotes jnylen@192.168.2.230:
scp target/x86_64-unknown-linux-gnu/release/migrate_seen_channels jnylen@192.168.2.230:
ssh jnylen@192.168.2.230 "systemctl --user start enju"
ssh jnylen@192.168.2.230 "systemctl --user start suzuka"