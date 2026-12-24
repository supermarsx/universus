FROM valkey/valkey:9.2.2-alpine@sha256:63acba13b60aa26caba528dd1db935fc635607daf043cd49f76162187059784c

# The original starts as root. A new volume takes its owner from this directory.
RUN chown 10001:10001 /data && chmod 0700 /data
COPY valkey.conf /usr/local/etc/valkey/valkey.conf
COPY --chmod=0755 entrypoint.sh /usr/local/bin/universus-cache

USER 10001:10001
EXPOSE 6379
ENTRYPOINT ["/usr/local/bin/universus-cache"]
CMD []
