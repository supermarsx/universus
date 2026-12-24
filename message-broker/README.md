# Message broker

The image of the Compose service `message-broker`: the official one of [LavinMQ](https://lavinmq.com) with `lavinmq.ini`, as a user without rights. It speaks AMQP 0.9.1. Usage events wait in it until `rust-analytics-worker` has stored them. When it does not take one, the API gateway stores the event in the database itself.

- **Account.** There is one, from `MESSAGE_BROKER_USER` and `MESSAGE_BROKER_PASSWORD`. `entrypoint.sh` makes it anew at each start, so a change counts after `docker compose up -d`, and the account `guest` never exists.
- **Safety.** An event is confirmed only after it was written to the disk (`sync` in `lavinmq.ini`).
- **Space.** With less than 1 GB free on the disk, or with 1 GB in a queue, it takes no more. It never drops what it has. If the disk is full to the last byte all the same, it can end; it starts again when there is room.
- **To look inside:** `docker compose exec message-broker lavinmqctl list_queues`, or its page on `127.0.0.1`, port `MESSAGE_BROKER_MANAGEMENT_PORT`.
- **A new version, or another product,** has to pass `cargo test -p app-analytics-worker --test broker_guarantees` first. The tests need Docker and nothing else.
