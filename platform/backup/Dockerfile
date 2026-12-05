# Backup tools image for the LOCAL rehearsal only (rehearse.sh): pg_dump 17 + rclone. In production the same
# scripts run natively (platform/systemd/platform-backup.service), with no container.
#
#   docker build -t baldosa-backup:local platform/backup
#
# The PostgreSQL client major version must match the server (postgres:17).
FROM alpine:3.24

RUN apk add --no-cache postgresql17-client rclone ca-certificates tzdata \
 && addgroup -S -g 10002 backup \
 && adduser -S -D -H -u 10002 -G backup -s /sbin/nologin backup \
 && mkdir -p /backups \
 && chown backup:backup /backups

COPY --chmod=0755 lib.sh entrypoint.sh backup.sh restore.sh /usr/local/lib/baldosa-backup/

ENV TZ=UTC \
    BACKUP_WORK_DIR=/backups
USER 10002:10002
WORKDIR /backups
VOLUME ["/backups"]

HEALTHCHECK --interval=5m --timeout=10s --start-period=1m --retries=1 \
    CMD ["/usr/local/lib/baldosa-backup/entrypoint.sh", "healthcheck"]

ENTRYPOINT ["/usr/local/lib/baldosa-backup/entrypoint.sh"]
CMD ["schedule"]
