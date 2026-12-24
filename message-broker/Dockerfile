FROM cloudamqp/lavinmq:2.12.1@sha256:19e182aef004e1c944fc1b4d91775a7a58e5604ec5224401292044fb1cac82a0

# The original runs as root. A new volume takes its owner from this directory.
RUN install -d -o 10001 -g 10001 -m 0700 /var/lib/lavinmq
COPY lavinmq.ini /etc/lavinmq/lavinmq.ini
COPY --chmod=0755 entrypoint.sh healthy.sh /usr/local/bin/

USER 10001:10001
EXPOSE 5672 5671 15672
HEALTHCHECK --interval=10s --timeout=20s --retries=3 --start-period=1m CMD ["/usr/local/bin/healthy.sh"]
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
