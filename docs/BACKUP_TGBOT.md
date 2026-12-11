# Backups and Telegram bot (v0.20.1)

```
echo 'a long passphrase' > /etc/peyvand/backup.pass && chmod 600 /etc/peyvand/backup.pass
peyvand backup run --pass-file /etc/peyvand/backup.pass --keep 14      # default sources: /etc/peyvand, /var/lib/peyvand
peyvand backup list
peyvand backup verify FILE --pass-file ...
peyvand backup restore FILE --to /root/restore --pass-file ...          # review, then copy files into place yourself

peyvand tgbot --token BOT_TOKEN --admin 123456789
```
Keep the passphrase somewhere else too: without it a backup cannot be opened.
