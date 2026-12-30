FROM alpine@sha256:ce64758a109eb420d874a118f87920e625e12d3634e03b4a5573fd9f6e5d3507
RUN apk add --no-cache xvfb x11vnc tk font-dejavu
RUN adduser -D demo
USER demo
ENV HOME=/home/demo DISPLAY=:98
WORKDIR /home/demo
