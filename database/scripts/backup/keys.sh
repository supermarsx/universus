#!/bin/sh
# Prints a new pair of keys. Keep the output away from the server.
set -eu
umask 077
# The classic kind: the newer one has public keys of 2,000 characters.
identity=$(age-keygen -pq=false 2>/dev/null)
echo "$identity"
echo "# For .env on the server:"
echo "# BACKUP_ENCRYPTION_RECIPIENT=$(echo "$identity" | sed -n 's/^# public key: //p')"
