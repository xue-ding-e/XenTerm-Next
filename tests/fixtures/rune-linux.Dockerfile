# No project files, profile or user credentials go into this image.
FROM alpine@sha256:ce64758a109eb420d874a118f87920e625e12d3634e03b4a5573fd9f6e5d3507
RUN apk add --no-cache openssh-server openssh-sftp-server bash coreutils procps
RUN mkdir -p /run/sshd && adduser -D -s /bin/bash demo
