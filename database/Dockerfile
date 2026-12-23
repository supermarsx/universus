FROM postgres:16-alpine@sha256:e7642ac3e515e24afb33f63eb6a21f3326e4c0ae6110129f5ef206ee48502c93

ENV POSTGRES_DB=universus_rpg \
    POSTGRES_USER=postgres

COPY scripts/init-db.sh /docker-entrypoint-initdb.d/00-init-db.sh
COPY sql /docker-entrypoint-initdb.d/sql
COPY scripts /opt/universus/database/scripts
COPY sql /opt/universus/database/sql
COPY tests /opt/universus/database/tests

# A Windows checkout may hold the scripts with CRLF, which /bin/sh cannot start.
RUN sed -i 's/\r$//' /docker-entrypoint-initdb.d/00-init-db.sh \
    /opt/universus/database/scripts/*.sh \
    && chmod +x /docker-entrypoint-initdb.d/00-init-db.sh \
    /opt/universus/database/scripts/*.sh

EXPOSE 5432
