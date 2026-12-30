"""PTY and SFTP peer for the Rune UI test, started by the Rust test only.

The SSH transport, authentication, PTY requests and resizes are real. The
interactive line editor has a fixed vocabulary and never starts a host shell.
The only file is served from memory. No external forwarding is accepted.
"""
import codecs
import json
import logging
import socket
import stat
import sys
import threading
import time
import unicodedata

import paramiko

logging.getLogger("paramiko").setLevel(logging.CRITICAL)
PROMPT = b"demo@rune-lab:~$ "
BANNER = b"Welcome to the isolated Rune SSH fixture\r\n\r\n"


class Files(paramiko.SFTPServerInterface):
    def canonicalize(self, path):
        return "/" if path in ("", ".", "/") else "/fixture.txt"

    def list_folder(self, path):
        item = paramiko.SFTPAttributes()
        item.filename = "fixture.txt"
        item.st_mode = stat.S_IFREG | 0o600
        item.st_size = 8
        item.st_uid = item.st_gid = 0
        item.st_atime = item.st_mtime = 1
        return [item]

    def stat(self, path):
        item = self.list_folder(path)[0]
        if path in (".", "/"):
            item.st_mode = stat.S_IFDIR | 0o700
        return item

    lstat = stat

    def open(self, path, flags, attr):
        import io
        handle = paramiko.SFTPHandle(flags)
        handle.readfile = io.BytesIO(b"fixture\n")
        return handle


def width(text):
    return sum(0 if unicodedata.combining(c) else
               2 if unicodedata.east_asian_width(c) in ("W", "F") else 1 for c in text)


class Server(paramiko.ServerInterface):
    def __init__(self, secret):
        self.secret = secret
        self.size = None

    def get_allowed_auths(self, username):
        return "password"

    def check_auth_password(self, username, password):
        if username == "demo" and password == self.secret:
            return paramiko.AUTH_SUCCESSFUL
        return paramiko.AUTH_FAILED

    def check_channel_request(self, kind, chanid):
        if kind == "session":
            return paramiko.OPEN_SUCCEEDED
        return paramiko.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED

    def check_channel_pty_request(self, channel, term, width, height, *args):
        if term != b"xterm-256color" or width < 2 or height < 1:
            return False
        self.size = (width, height)
        return True

    def check_channel_window_change_request(self, channel, width, height, *args):
        self.size = (width, height)
        return True

    def check_channel_shell_request(self, channel):
        if not self.size:
            return False
        threading.Thread(target=self.terminal, args=(channel,), daemon=True).start()
        return True

    def terminal(self, channel):
        text, cursor, escape = "", 0, ""
        decoder = codecs.getincrementaldecoder("utf-8")()
        try:
            channel.sendall(BANNER + PROMPT)
            while True:
                data = channel.recv(4096)
                if not data:
                    break
                for key in decoder.decode(data):
                    if escape:
                        escape += key
                        if len(escape) == 3:
                            if escape in ("\x1b[D", "\x1bOD"):
                                cursor = max(0, cursor - 1)
                            elif escape in ("\x1b[C", "\x1bOC"):
                                cursor = min(len(text), cursor + 1)
                            escape = ""
                        else:
                            continue
                    elif key == "\x1b":
                        escape = key
                        continue
                    elif key == "\x15":
                        text, cursor = "", 0
                    elif key in ("\x08", "\x7f"):
                        if cursor > 0:
                            text = text[:cursor-1] + text[cursor:]
                            cursor -= 1
                    elif key in "\r\n":
                        channel.sendall(b"\r\n")
                        if text == "pwd":
                            channel.sendall(b"/home/demo\r\n")
                        elif text == "ls":
                            channel.sendall((
                                "\x1b[1;36mprojects\x1b[0m        \x1b[1;34m文档\x1b[0m"
                                "       \x1b[35mphoto.png\x1b[0m\r\n"
                                "fixture.txt     \x1b[1;32mbuild.sh\x1b[0m   data.csv\r\n\r\n"
                            ).encode())
                        elif text == "size":
                            channel.sendall(("PTY %dx%d\r\n" % self.size).encode())
                        elif text == "alt":
                            channel.sendall(b"\x1b[?1049h\x1b[?1h\x1b[?25l\x1b[2J\x1b[4;10Halt-screen")
                            # In application cursor mode the left arrow must use SS3.
                            event = b""
                            while len(event) < 3:
                                more = channel.recv(3-len(event))
                                if not more:
                                    return
                                event += more
                            result = b"app-arrow-ok" if event == b"\x1bOD" else b"app-arrow-wrong"
                            channel.sendall(b"\x1b[?1l\x1b[?1049l\x1b[?25h"+result+b"\r\n")
                        elif text == "exit":
                            channel.send_exit_status(0)
                            channel.close()
                            return
                        else:
                            channel.sendall(b"fixture: text accepted\r\n")
                        text, cursor = "", 0
                        channel.sendall(PROMPT)
                        continue
                    elif key.isprintable():
                        text = text[:cursor]+key+text[cursor:]
                        cursor += 1
                    else:
                        continue
                    if len(text) > 512:
                        return
                    # Repaint like a line editor. The cursor is addressed by the peer,
                    # independently of Rune's text shaping or the client layout.
                    rest = width(text[cursor:])
                    suffix = ("\x1b[%dD" % rest).encode() if rest else b""
                    channel.sendall(b"\r\x1b[2K"+PROMPT+text.encode()+suffix)
        except (EOFError, OSError, paramiko.SSHException):
            return


def serve(sock, host_key, secret):
    transport = paramiko.Transport(sock)
    try:
        transport.add_server_key(host_key)
        transport.set_subsystem_handler("sftp", paramiko.SFTPServer, Files)
        transport.start_server(server=Server(secret))
        channels = []
        while transport.is_active():
            channel = transport.accept(0.1)
            if channel is not None:
                channels.append(channel)
    except (EOFError, OSError, paramiko.SSHException):
        pass
    finally:
        transport.close()


def main():
    secret = sys.stdin.readline().strip()
    if len(secret) < 32:
        sys.exit("Missing test session token")
    key = paramiko.RSAKey.generate(2048)
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.settimeout(0.3)
        listener.listen(8)
        print(json.dumps([listener.getsockname()[1], key.get_name(), key.get_base64()]), flush=True)
        deadline = time.monotonic()+120
        while time.monotonic() < deadline:
            try:
                sock, _ = listener.accept()
                threading.Thread(target=serve, args=(sock, key, secret), daemon=True).start()
            except socket.timeout:
                continue


if __name__ == "__main__":
    main()
