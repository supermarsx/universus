# Restoring

`recover.sh` (Linux) and `recover.ps1` (PowerShell) do the same: bring the game back
from its backups, or back from a failed upgrade. Read "Restoring" in
[docs/DEPLOYMENT.md](../../docs/DEPLOYMENT.md) first.

There is nothing here to start a backup: the service `backup` in `docker-compose.yml`
makes them, with the scripts in `database/scripts/backup`. Whether they are in order:

```sh
docker compose exec backup /opt/universus/database/scripts/backup/check.sh
```
