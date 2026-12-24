#!/bin/bash
# The broker answers, its queues have their limit, and its port for clients is open.
set -eu
port=5672
[ -z "${MESSAGE_BROKER_TLS_CERT_FILE:-}" ] || port=5671
[[ $(/usr/bin/lavinmqctl list_policies) == *queue-limit*reject-publish* ]]
exec 3<>"/dev/tcp/127.0.0.1/$port"
