#!/bin/sh
# Idempotent MinIO bootstrap for local development (run by the minio-init container).
set -eu

mc alias set local http://minio:9000 "$MINIO_ROOT_USER" "$MINIO_ROOT_PASSWORD"

# Public projection (world.json, chunks, tile documents, image variants): anonymous read.
# This is the local CDN: http://localhost:9000/baldosa-public
mc mb --ignore-existing local/baldosa-public
mc anonymous set download local/baldosa-public

# Private uploads and originals: no anonymous access; browsers PUT via presigned URLs only.
mc mb --ignore-existing local/baldosa-private
mc anonymous set none local/baldosa-private

echo "MinIO buckets ready: baldosa-public (anonymous read), baldosa-private (private)"
