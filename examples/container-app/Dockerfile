# A minimal external container app for rumahl OS.
#
# The image is imported from `docker save`, not pulled from a registry. Keep it
# small: the signed package accepts image archives up to 64 MiB.
FROM busybox:1.36.1

RUN mkdir -p /www
COPY www/index.html /www/index.html
COPY www/health /www/health

# The runtime also forces a non-root user, a read-only root and dropped
# capabilities; declaring it here keeps the image honest on its own.
USER 65534:65534
EXPOSE 8080

CMD ["httpd", "-f", "-p", "8080", "-h", "/www"]
