#!/usr/bin/env python3
"""Descriptor-pinned filesystem broker for the Cloudflare Pages static tooling.

Dependency-free Python 3 standard library only. Used by
`tools/cloudflare-pages/fsdirfd.mjs` (Node) over newline-delimited JSON on
stdin/stdout. Every filesystem operation on a child entry is relative to an
already-open directory file descriptor (`dir_fd=`) with `O_NOFOLLOW` on the
final component, so a swapped pathname or planted symlink can never redirect a
read, hash, write, rename or unlink to an unrelated tree.

Only owned filesystem metadata/content is exchanged; the broker never executes
or evaluates HTML, JavaScript, wasm or any scanned content, and never connects
to the network. It is invoked with an explicit interpreter and helper path by
the Node tooling (argument arrays, no shell).

Supported platforms: POSIX systems whose Python provides `os.open(...,
dir_fd=..., O_DIRECTORY|O_NOFOLLOW)`, `os.stat(..., dir_fd=,
follow_symlinks=False)`, `os.listdir(fd)`, `os.rename(..., src_dir_fd=,
dst_dir_fd=)`, `os.unlink(..., dir_fd=)`, `os.link(..., src_dir_fd=,
dst_dir_fd=)` and `os.fsync(fd)`. The broker preflights these on startup and
returns a typed ERR_PLATFORM error otherwise (for example on Windows).
"""

import base64
import errno
import hashlib
import json
import os
import re
import stat
import sys
import tempfile

O_DIRECTORY = getattr(os, "O_DIRECTORY", 0)
O_NOFOLLOW = getattr(os, "O_NOFOLLOW", 0)
O_CLOEXEC = getattr(os, "O_CLOEXEC", 0)
DIR_OPEN_FLAGS = os.O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC
O_NONBLOCK = getattr(os, "O_NONBLOCK", 0)
FILE_OPEN_FLAGS = os.O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK
CHUNK = 1024 * 1024


class BrokerError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message


def fs_error_code(exc, default="ERR_IO"):
    if isinstance(exc, OSError) and exc.errno is not None:
        name = errno.errorcode.get(exc.errno)
        if name:
            return f"ERR_{name}"
    return default


def safe_message(text):
    """Strips path-like tokens and control characters from diagnostic text."""
    if not isinstance(text, str):
        text = ""
    cleaned = re.sub(r"(?:[A-Za-z]:)?[/\\][^\s,;()'\"]+", "<path>", text)
    cleaned = "".join(ch if 32 <= ord(ch) < 127 else "?" for ch in cleaned)
    if len(cleaned) > 240:
        cleaned = cleaned[:237] + "..."
    return cleaned


def identity(st):
    return f"{st.st_dev}:{st.st_ino}"


def stat_fields(st):
    mode = st.st_mode
    if stat.S_ISLNK(mode):
        kind = "symlink"
    elif stat.S_ISDIR(mode):
        kind = "dir"
    elif stat.S_ISREG(mode):
        kind = "file"
    else:
        kind = "other"
    return {
        "type": kind,
        "dev": str(st.st_dev),
        "ino": str(st.st_ino),
        "identity": identity(st),
        "size": str(st.st_size),
        "mtime_ns": str(st.st_mtime_ns),
        "ctime_ns": str(st.st_ctime_ns),
        "mode": mode & 0o7777,
    }


def stat_path(path, follow_symlinks=False):
    try:
        st = os.stat(path, follow_symlinks=follow_symlinks)
    except FileNotFoundError:
        return {"type": "missing"}
    except OSError as exc:
        return {"type": "error", "error_code": fs_error_code(exc), "message": safe_message(str(exc))}
    return stat_fields(st)


def stat_at(fd, name):
    st = os.stat(name, dir_fd=fd, follow_symlinks=False)
    return stat_fields(st)


def path_to_bytes(path):
    return os.fsencode(path)


def name_from_b64(text):
    if not isinstance(text, str):
        raise BrokerError("ERR_ARGS", "name must be a base64 string")
    try:
        raw = base64.b64decode(text, validate=True)
    except Exception:
        raise BrokerError("ERR_ARGS", "invalid base64 name")
    if len(raw) == 0 or b"/" in raw or b"\x00" in raw or raw in (b".", b".."):
        raise BrokerError("ERR_ARGS", "unsafe entry name")
    return raw


def b64(data):
    return base64.b64encode(data).decode("ascii")


def snapshot_stat(fields):
    return (
        fields.get("dev"),
        fields.get("ino"),
        fields.get("size"),
        fields.get("mtime_ns"),
        fields.get("ctime_ns"),
        fields.get("type"),
    )


class Broker:
    def __init__(self):
        self.handles = {}
        self.next_handle = 1
        self.closed = False

    # -- handle management -------------------------------------------------
    def add_handle(self, fd):
        handle = self.next_handle
        self.next_handle += 1
        self.handles[handle] = fd
        return handle

    def get_fd(self, handle):
        if not isinstance(handle, int) or handle not in self.handles:
            raise BrokerError("ERR_HANDLE", "unknown or closed directory handle")
        return self.handles[handle]

    def close_handle(self, handle):
        fd = self.handles.pop(handle, None)
        if fd is None:
            raise BrokerError("ERR_HANDLE", "unknown or closed directory handle")
        os.close(fd)

    def close_all(self):
        for handle in list(self.handles):
            try:
                self.close_handle(handle)
            except OSError:
                pass
        self.closed = True

    # -- operations --------------------------------------------------------
    def op_ping(self, _request):
        return {"python": sys.version.split()[0], "platform": sys.platform}

    def op_shutdown(self, _request):
        return {"shutdown": True}

    def _open_directory(self, request, reject_fs_root):
        path = request.get("path")
        if not isinstance(path, str) or path == "" or "\x00" in path:
            raise BrokerError("ERR_ARGS", "path must be a non-empty string")
        try:
            initial = os.lstat(path_to_bytes(path))
        except FileNotFoundError:
            raise BrokerError("ERR_ROOT_MISSING" if reject_fs_root else "ERR_JSON_PATH", "directory does not exist")
        except OSError as exc:
            raise BrokerError("ERR_ROOT_MISSING" if reject_fs_root else "ERR_JSON_PATH", f"directory could not be inspected ({fs_error_code(exc)})")
        if stat.S_ISLNK(initial.st_mode):
            raise BrokerError("ERR_ROOT_SYMLINK" if reject_fs_root else "ERR_JSON_PATH", "directory path must not be a symbolic link")
        if not stat.S_ISDIR(initial.st_mode):
            raise BrokerError("ERR_ROOT_NOT_DIR" if reject_fs_root else "ERR_JSON_PATH", "path must be a regular directory")
        try:
            real = os.path.realpath(path_to_bytes(path))
        except OSError as exc:
            raise BrokerError("ERR_ROOT_MISSING" if reject_fs_root else "ERR_JSON_PATH", f"directory could not be resolved ({fs_error_code(exc)})")
        try:
            real_st = os.lstat(real)
        except FileNotFoundError:
            raise BrokerError("ERR_ROOT_MISSING" if reject_fs_root else "ERR_JSON_PATH", "resolved directory does not exist")
        except OSError as exc:
            raise BrokerError("ERR_ROOT_MISSING" if reject_fs_root else "ERR_JSON_PATH", f"resolved directory could not be inspected ({fs_error_code(exc)})")
        if stat.S_ISLNK(real_st.st_mode) or not stat.S_ISDIR(real_st.st_mode):
            raise BrokerError("ERR_ROOT_CHANGED" if reject_fs_root else "ERR_JSON_PATH", "resolved directory changed type during validation")
        if (real_st.st_dev, real_st.st_ino) != (initial.st_dev, initial.st_ino):
            raise BrokerError("ERR_ROOT_CHANGED" if reject_fs_root else "ERR_JSON_PATH", "directory identity changed between initial inspection and realpath resolution")
        real_text = os.fsdecode(real)
        if reject_fs_root and (os.path.dirname(real_text) == real_text or real_text == os.sep):
            raise BrokerError("ERR_ROOT_UNSAFE", "root must not be a filesystem root")
        try:
            fd = os.open(real, DIR_OPEN_FLAGS)
        except OSError as exc:
            raise BrokerError("ERR_ROOT_CHANGED" if reject_fs_root else "ERR_JSON_PATH", f"directory could not be opened without following links ({fs_error_code(exc)})")
        try:
            fd_st = os.fstat(fd)
            if not stat.S_ISDIR(fd_st.st_mode) or (fd_st.st_dev, fd_st.st_ino) != (initial.st_dev, initial.st_ino):
                raise BrokerError("ERR_ROOT_CHANGED" if reject_fs_root else "ERR_JSON_PATH", "opened directory identity does not match the validated directory")
            handle = self.add_handle(fd)
            ancestors = []
            if reject_fs_root:
                parts = [p for p in real_text.split(os.sep) if p != ""]
                current = os.sep
                for part in parts[:-1]:
                    current = os.path.join(current, part)
                    anc_st = os.lstat(current)
                    if stat.S_ISLNK(anc_st.st_mode) or not stat.S_ISDIR(anc_st.st_mode):
                        raise BrokerError("ERR_ROOT_CHANGED", "an ancestor directory changed type during root validation")
                    ancestors.append({
                        "path_b64": b64(os.fsencode(current)),
                        "identity": identity(anc_st),
                        "dev": str(anc_st.st_dev),
                        "ino": str(anc_st.st_ino),
                        "type": "dir",
                    })
            return {
                "handle": handle,
                "real": real_text,
                "identity": identity(fd_st),
                "stat": stat_fields(fd_st),
                "ancestors": ancestors,
            }
        except Exception:
            try:
                os.close(fd)
            except OSError:
                pass
            raise

    def op_open_root(self, request):
        return self._open_directory(request, True)

    def op_open_dir(self, request):
        return self._open_directory(request, False)

    def op_close(self, request):
        self.close_handle(request.get("handle"))
        return {"closed": True}

    def op_stat_path(self, request):
        path_b64 = request.get("path_b64")
        if path_b64 is not None:
            try:
                raw = base64.b64decode(path_b64, validate=True)
            except Exception:
                raise BrokerError("ERR_ARGS", "invalid path_b64")
            if not raw or b"\x00" in raw:
                raise BrokerError("ERR_ARGS", "path_b64 must be a non-empty path")
            return stat_path(raw, follow_symlinks=False)
        path = request.get("path")
        if not isinstance(path, str) or path == "" or "\x00" in path:
            raise BrokerError("ERR_ARGS", "path must be a non-empty string")
        return stat_path(path_to_bytes(path), follow_symlinks=False)

    def op_stat_at(self, request):
        fd = self.get_fd(request.get("handle"))
        name = name_from_b64(request.get("name_b64"))
        try:
            return stat_at(fd, name)
        except FileNotFoundError:
            return {"type": "missing"}
        except OSError as exc:
            return {"type": "error", "error_code": fs_error_code(exc), "message": safe_message(str(exc))}

    def op_snapshot_dir(self, request):
        fd = self.get_fd(request.get("handle"))
        try:
            names = os.listdir(fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"directory could not be read ({fs_error_code(exc)})")
        entries = []
        for name in names:
            raw = os.fsencode(name)
            entry = {"name_b64": b64(raw)}
            try:
                fields = stat_at(fd, raw)
                entry.update(fields)
            except OSError as exc:
                entry.update({"type": "error", "error_code": fs_error_code(exc), "message": safe_message(str(exc))})
            entries.append((raw, entry))
        entries.sort(key=lambda item: item[0])
        return {"entries": [entry for _, entry in entries]}

    def op_lstat_many(self, request):
        fd = self.get_fd(request.get("handle"))
        names = request.get("names_b64")
        if not isinstance(names, list):
            raise BrokerError("ERR_ARGS", "names_b64 must be a list")
        out = []
        for text in names:
            raw = name_from_b64(text)
            try:
                fields = stat_at(fd, raw)
                fields["type_ok"] = True
            except FileNotFoundError:
                fields = {"type": "missing"}
            except OSError as exc:
                fields = {"type": "error", "error_code": fs_error_code(exc), "message": safe_message(str(exc))}
            out.append(fields)
        return {"stats": out}

    def op_open_dir_at(self, request):
        parent_fd = self.get_fd(request.get("handle"))
        name = name_from_b64(request.get("name_b64"))
        expected_dev = request.get("expected_dev")
        expected_ino = request.get("expected_ino")
        try:
            fd = os.open(name, DIR_OPEN_FLAGS, dir_fd=parent_fd)
        except OSError as exc:
            raise BrokerError("ERR_DIR_CHANGED", f"child directory could not be opened relative to its parent descriptor ({fs_error_code(exc)})")
        try:
            st = os.fstat(fd)
            if not stat.S_ISDIR(st.st_mode):
                raise BrokerError("ERR_DIR_CHANGED", "child entry is not a regular directory")
            if expected_dev is not None and expected_ino is not None:
                if str(st.st_dev) != str(expected_dev) or str(st.st_ino) != str(expected_ino):
                    raise BrokerError("ERR_DIR_CHANGED", "child directory identity changed before descriptor-relative open")
            handle = self.add_handle(fd)
            return {"handle": handle, "stat": stat_fields(st)}
        except Exception:
            try:
                os.close(fd)
            except OSError:
                pass
            raise

    def op_hash_files(self, request):
        fd = self.get_fd(request.get("handle"))
        entries = request.get("entries")
        cap = request.get("cap_bytes")
        if not isinstance(entries, list) or not isinstance(cap, int) or cap <= 0:
            raise BrokerError("ERR_ARGS", "entries list and positive cap_bytes are required")
        results = []
        for entry in entries:
            results.append(self._hash_one(fd, entry, cap))
        return {"results": results}

    def _hash_one(self, dir_fd, entry, cap):
        name = name_from_b64(entry.get("name_b64"))
        expected = snapshot_stat(entry)
        want_text = bool(entry.get("want_text"))
        want_head = bool(entry.get("want_head"))
        try:
            st0 = os.stat(name, dir_fd=dir_fd, follow_symlinks=False)
        except FileNotFoundError:
            return {"ok": False, "code": "ERR_ENTRY_CHANGED", "message": "entry disappeared before opening", "bytes": 0, "sha256": None, "text_b64": None, "head_b64": None}
        except OSError as exc:
            return {"ok": False, "code": "ERR_UNREADABLE_FILE", "message": f"entry could not be inspected ({fs_error_code(exc)})", "bytes": 0, "sha256": None, "text_b64": None, "head_b64": None}
        fields0 = stat_fields(st0)
        try:
            expected_size = int(entry.get("size"))
        except Exception:
            expected_size = -1
        if fields0["type"] != "file":
            return {"ok": False, "code": "ERR_NON_REGULAR", "message": "entry is not a regular file", "bytes": int(st0.st_size), "sha256": None, "text_b64": None, "head_b64": None}
        if st0.st_size > cap:
            return {"ok": False, "code": "ERR_FILE_TOO_LARGE", "message": f"uncompressed file is {st0.st_size} bytes, exceeding the {cap}-byte per-file limit", "bytes": int(st0.st_size), "sha256": None, "text_b64": None, "head_b64": None}
        if snapshot_stat(fields0) != expected:
            # Check specifically whether inode/type changed versus only metadata
            # (same-size in-place mutation) for a clearer error code.
            identity_changed = fields0.get("dev") != entry.get("dev") or fields0.get("ino") != entry.get("ino") or fields0.get("type") != entry.get("type")
            return {
                "ok": False,
                "code": "ERR_ENTRY_CHANGED" if identity_changed else "ERR_FILE_CHANGED",
                "message": "entry identity or metadata changed before reading" if identity_changed else "file changed before reading/hashing (size, mtime or ctime differs from directory snapshot)",
                "bytes": expected_size if expected_size >= 0 else int(st0.st_size),
                "sha256": None,
                "text_b64": None,
                "head_b64": None,
            }
        try:
            ffd = os.open(name, FILE_OPEN_FLAGS, dir_fd=dir_fd)
        except OSError as exc:
            code = "ERR_SYMLINK" if exc.errno == errno.ELOOP else "ERR_UNREADABLE_FILE"
            return {"ok": False, "code": code, "message": f"file could not be opened without following links ({fs_error_code(exc)})", "bytes": int(st0.st_size), "sha256": None, "text_b64": None, "head_b64": None}
        try:
            fst = os.fstat(ffd)
            if not stat.S_ISREG(fst.st_mode):
                return {"ok": False, "code": "ERR_NON_REGULAR", "message": "entry is not a regular file", "bytes": int(st0.st_size), "sha256": None, "text_b64": None, "head_b64": None}
            fields_open = stat_fields(fst)
            if snapshot_stat(fields_open) != expected:
                return {
                    "ok": False,
                    "code": "ERR_FILE_CHANGED",
                    "message": "opened file identity or metadata does not match the directory snapshot",
                    "bytes": int(fst.st_size),
                    "sha256": None,
                    "text_b64": None,
                    "head_b64": None,
                }
            if fst.st_size > cap:
                return {"ok": False, "code": "ERR_FILE_TOO_LARGE", "message": f"uncompressed file is {fst.st_size} bytes, exceeding the {cap}-byte per-file limit", "bytes": int(fst.st_size), "sha256": None, "text_b64": None, "head_b64": None}
            hasher = hashlib.sha256()
            total = 0
            text_parts = []
            head = b""
            too_large = False
            while True:
                try:
                    chunk = os.read(ffd, CHUNK)
                except OSError as exc:
                    return {"ok": False, "code": "ERR_UNREADABLE_FILE", "message": f"file could not be read ({fs_error_code(exc)})", "bytes": total, "sha256": None, "text_b64": None, "head_b64": None}
                if not chunk:
                    break
                total += len(chunk)
                if total > cap:
                    too_large = True
                    break
                hasher.update(chunk)
                if want_head and len(head) < 8:
                    head += chunk[: 8 - len(head)]
                if want_text:
                    text_parts.append(chunk)
            if too_large:
                return {"ok": False, "code": "ERR_FILE_TOO_LARGE", "message": f"file grew beyond the {cap}-byte per-file limit while being read", "bytes": total, "sha256": None, "text_b64": None, "head_b64": None}
            try:
                fst_after = os.fstat(ffd)
            except OSError as exc:
                return {"ok": False, "code": "ERR_FILE_CHANGED", "message": f"file metadata could not be re-read after hashing ({fs_error_code(exc)})", "bytes": total, "sha256": None, "text_b64": None, "head_b64": None}
            fields_after = stat_fields(fst_after)
            if snapshot_stat(fields_after) != expected or total != fst.st_size:
                return {"ok": False, "code": "ERR_FILE_CHANGED", "message": "file changed while being read/hashed (size, mtime, ctime, size-read or identity changed)", "bytes": total, "sha256": None, "text_b64": None, "head_b64": None}
            # Re-check the directory entry path identity relative to the pinned
            # parent descriptor after reading; if a hook swapped the pathname,
            # discard the hash rather than reporting bytes for a replaced entry.
            try:
                live = os.stat(name, dir_fd=dir_fd, follow_symlinks=False)
                fields_live = stat_fields(live)
            except OSError:
                fields_live = {"type": "missing"}
            if fields_live.get("type") != "file" or fields_live.get("dev") != entry.get("dev") or fields_live.get("ino") != entry.get("ino"):
                return {"ok": False, "code": "ERR_ENTRY_CHANGED", "message": "entry identity changed after reading; hash discarded", "bytes": total, "sha256": None, "text_b64": None, "head_b64": None}
            digest = hasher.hexdigest()
            try:
                os.close(ffd)
                ffd = None
            except OSError as exc:
                return {"ok": False, "code": "ERR_UNREADABLE_FILE", "message": f"file descriptor close failed ({fs_error_code(exc)})", "bytes": total, "sha256": None, "text_b64": None, "head_b64": None}
            return {
                "ok": True,
                "code": None,
                "message": None,
                "bytes": total,
                "sha256": digest,
                "text_b64": b64(b"".join(text_parts)) if want_text else None,
                "head_b64": b64(head) if want_head else None,
            }
        finally:
            if 'ffd' in locals() and ffd is not None:
                try:
                    os.close(ffd)
                except OSError:
                    pass

    def op_rename_at(self, request):
        src_fd = self.get_fd(request.get("src_handle"))
        dst_fd = self.get_fd(request.get("dst_handle"))
        src = name_from_b64(request.get("src_name_b64"))
        dst = name_from_b64(request.get("dst_name_b64"))
        try:
            os.rename(src, dst, src_dir_fd=src_fd, dst_dir_fd=dst_fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"rename relative to pinned directory failed ({fs_error_code(exc)})")
        return {"renamed": True}

    def op_unlink_at(self, request):
        fd = self.get_fd(request.get("handle"))
        name = name_from_b64(request.get("name_b64"))
        try:
            os.unlink(name, dir_fd=fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"unlink relative to pinned directory failed ({fs_error_code(exc)})")
        return {"unlinked": True}

    def op_rmdir_at(self, request):
        fd = self.get_fd(request.get("handle"))
        name = name_from_b64(request.get("name_b64"))
        try:
            os.rmdir(name, dir_fd=fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"rmdir relative to pinned directory failed ({fs_error_code(exc)})")
        return {"removed": True}

    def op_link_at(self, request):
        src_fd = self.get_fd(request.get("src_handle"))
        dst_fd = self.get_fd(request.get("dst_handle"))
        src = name_from_b64(request.get("src_name_b64"))
        dst = name_from_b64(request.get("dst_name_b64"))
        try:
            os.link(src, dst, src_dir_fd=src_fd, dst_dir_fd=dst_fd, follow_symlinks=False)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"hard link relative to pinned directory failed ({fs_error_code(exc)})")
        return {"linked": True}

    def op_write_new_at(self, request):
        fd = self.get_fd(request.get("handle"))
        name = name_from_b64(request.get("name_b64"))
        try:
            content = base64.b64decode(request.get("content_b64"), validate=True)
        except Exception:
            raise BrokerError("ERR_ARGS", "invalid content_b64")
        mode = request.get("mode", 0o644)
        if not isinstance(mode, int) or mode < 0 or mode > 0o7777:
            raise BrokerError("ERR_ARGS", "invalid mode")
        try:
            out_fd = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | O_NOFOLLOW | O_CLOEXEC, mode, dir_fd=fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"temporary file could not be created relative to pinned directory ({fs_error_code(exc)})")
        try:
            os.fchmod(out_fd, mode)
            view = memoryview(content)
            written = 0
            while written < len(content):
                try:
                    count = os.write(out_fd, view[written:])
                except OSError as exc:
                    raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"temporary file could not be written ({fs_error_code(exc)})")
                if count <= 0:
                    raise BrokerError("ERR_JSON_PATH", "temporary file write made no progress")
                written += count
            try:
                os.fsync(out_fd)
            except OSError as exc:
                raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"temporary file fsync failed on success path ({fs_error_code(exc)})")
            try:
                os.close(out_fd)
                out_fd = None
            except OSError as exc:
                raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"temporary file close failed on success path ({fs_error_code(exc)})")
            st = os.stat(name, dir_fd=fd, follow_symlinks=False)
            return {"stat": stat_fields(st), "bytes": len(content)}
        finally:
            if out_fd is not None:
                try:
                    os.close(out_fd)
                except OSError:
                    pass

    def op_read_file_at(self, request):
        fd = self.get_fd(request.get("handle"))
        name = name_from_b64(request.get("name_b64"))
        expected_dev = request.get("expected_dev")
        expected_ino = request.get("expected_ino")
        max_bytes = request.get("max_bytes", 1024 * 1024)
        if not isinstance(max_bytes, int) or max_bytes <= 0:
            raise BrokerError("ERR_ARGS", "invalid max_bytes")
        try:
            lflat = os.stat(name, dir_fd=fd, follow_symlinks=False)
        except FileNotFoundError:
            raise BrokerError("ENOENT", "file is missing")
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"file could not be inspected ({fs_error_code(exc)})")
        if stat.S_ISLNK(lflat.st_mode):
            raise BrokerError("ERR_JSON_PATH", "file must not be a symbolic link")
        if not stat.S_ISREG(lflat.st_mode):
            raise BrokerError("ERR_JSON_PATH", "file must be a regular file")
        if lflat.st_size > max_bytes:
            raise BrokerError("ERR_FILE_TOO_LARGE", "file exceeds the bounded verification read limit")
        if expected_dev is not None and expected_ino is not None:
            if str(lflat.st_dev) != str(expected_dev) or str(lflat.st_ino) != str(expected_ino):
                raise BrokerError("ERR_JSON_PATH", "file identity changed; refusing to read replacement content")
        temp_identity = (lflat.st_dev, lflat.st_ino)
        temp_meta = (lflat.st_dev, lflat.st_ino, lflat.st_size, lflat.st_mtime_ns, lflat.st_ctime_ns, lflat.st_mode)
        try:
            ffd = os.open(name, FILE_OPEN_FLAGS, dir_fd=fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"file could not be opened without following links ({fs_error_code(exc)})")
        try:
            st = os.fstat(ffd)
            if not stat.S_ISREG(st.st_mode):
                raise BrokerError("ERR_JSON_PATH", "opened file is not regular")
            if (st.st_dev, st.st_ino) != temp_identity:
                raise BrokerError("ERR_JSON_PATH", "opened file identity does not match inspected entry")
            if (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns, st.st_mode) != temp_meta:
                raise BrokerError("ERR_FILE_CHANGED", "opened file metadata does not match pre-open snapshot")
            if expected_dev is not None and expected_ino is not None:
                if str(st.st_dev) != str(expected_dev) or str(st.st_ino) != str(expected_ino):
                    raise BrokerError("ERR_JSON_PATH", "opened file identity does not match expected identity")
            if st.st_size > max_bytes:
                raise BrokerError("ERR_FILE_TOO_LARGE", "file exceeds the bounded verification read limit")
            chunks = []
            total = 0
            while True:
                try:
                    chunk = os.read(ffd, 65536)
                except OSError as exc:
                    raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"file could not be read ({fs_error_code(exc)})")
                if not chunk:
                    break
                total += len(chunk)
                if total > max_bytes:
                    raise BrokerError("ERR_FILE_TOO_LARGE", "file exceeds the bounded verification read limit")
                chunks.append(chunk)
            st_after = os.fstat(ffd)
            try:
                os.close(ffd)
                ffd = None
            except OSError as exc:
                raise BrokerError(fs_error_code(exc, "ERR_JSON_PATH"), f"file close failed on success path ({fs_error_code(exc)})")
            if (st_after.st_dev, st_after.st_ino, st_after.st_size, st_after.st_mtime_ns, st_after.st_ctime_ns, st_after.st_mode) != temp_meta or total != st.st_size:
                raise BrokerError("ERR_FILE_CHANGED", "file changed while being read")
            try:
                live = os.stat(name, dir_fd=fd, follow_symlinks=False)
                live_ok = stat.S_ISREG(live.st_mode) and (live.st_dev, live.st_ino) == (st.st_dev, st.st_ino)
            except OSError:
                live_ok = False
            if not live_ok:
                raise BrokerError("ERR_ENTRY_CHANGED", "file path identity changed while reading; content discarded")
            content = b"".join(chunks)
            return {
                "bytes": len(content),
                "sha256": hashlib.sha256(content).hexdigest(),
                "content_b64": b64(content),
                "stat": stat_fields(st),
            }
        finally:
            if 'ffd' in locals() and ffd is not None:
                try:
                    os.close(ffd)
                except OSError:
                    pass

    def op_fsync_dir(self, request):
        fd = self.get_fd(request.get("handle"))
        try:
            os.fsync(fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc, "ERR_FSYNC"), f"directory fsync failed ({fs_error_code(exc)})")
        return {"synced": True}

    def op_rename_at_checked(self, request):
        """rename_at with expected source and (optionally) destination state checked immediately before."""
        src_fd = self.get_fd(request.get("src_handle"))
        dst_fd = self.get_fd(request.get("dst_handle"))
        src = name_from_b64(request.get("src_name_b64"))
        dst = name_from_b64(request.get("dst_name_b64"))
        expected_dev = request.get("expected_dev")
        expected_ino = request.get("expected_ino")
        expect_dst = request.get("expect_dst")
        try:
            st = os.stat(src, dir_fd=src_fd, follow_symlinks=False)
        except FileNotFoundError:
            raise BrokerError("ERR_ENTRY_CHANGED", "source entry disappeared before rename")
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"source entry could not be inspected ({fs_error_code(exc)})")
        if expected_dev is not None and expected_ino is not None:
            if str(st.st_dev) != str(expected_dev) or str(st.st_ino) != str(expected_ino):
                raise BrokerError("ERR_ENTRY_CHANGED", "source entry identity changed before rename")
        if expect_dst is not None:
            try:
                dst_st = os.stat(dst, dir_fd=dst_fd, follow_symlinks=False)
                dst_info = stat_fields(dst_st)
            except FileNotFoundError:
                dst_info = {"type": "missing"}
            except OSError as exc:
                raise BrokerError(fs_error_code(exc), f"destination entry could not be inspected ({fs_error_code(exc)})")
            mode = expect_dst.get("mode") if isinstance(expect_dst, dict) else None
            if mode == "missing":
                if dst_info["type"] != "missing":
                    raise BrokerError("ERR_ENTRY_CHANGED", "destination entry appeared before rename")
            elif mode == "identity":
                if dst_info.get("type") != expect_dst.get("type", "file"):
                    raise BrokerError("ERR_ENTRY_CHANGED", "destination entry type changed before rename")
                if str(dst_info.get("dev")) != str(expect_dst.get("dev")) or str(dst_info.get("ino")) != str(expect_dst.get("ino")):
                    raise BrokerError("ERR_ENTRY_CHANGED", "destination entry identity changed before rename")
            else:
                raise BrokerError("ERR_ARGS", "invalid expect_dst mode")
        try:
            os.rename(src, dst, src_dir_fd=src_fd, dst_dir_fd=dst_fd)
        except OSError as exc:
            raise BrokerError(fs_error_code(exc), f"rename relative to pinned directory failed ({fs_error_code(exc)})")
        return {"renamed": True, "stat": stat_fields(st)}


def preflight():
    """Checks Python/stdlib dir_fd operations in an owned temp directory."""
    if O_DIRECTORY == 0 or O_NOFOLLOW == 0:
        raise BrokerError("ERR_PLATFORM", "Python os lacks O_DIRECTORY/O_NOFOLLOW required for descriptor-pinned operations")
    for name in ("open", "stat", "listdir", "rename", "unlink", "link", "fsync"):
        if not hasattr(os, name):
            raise BrokerError("ERR_PLATFORM", f"Python os.{name} is unavailable")
    root = tempfile.mkdtemp(prefix="d2s-cf-preflight-")
    try:
        fd = os.open(root, DIR_OPEN_FLAGS)
        try:
            os.mkdir("a", 0o755, dir_fd=fd)
            os.mkdir("b", 0o755, dir_fd=fd)
            os.rename("a", "c", src_dir_fd=fd, dst_dir_fd=fd)
            os.symlink("b", "link", dir_fd=fd)
            if not stat.S_ISLNK(os.stat("link", dir_fd=fd, follow_symlinks=False).st_mode):
                raise BrokerError("ERR_PLATFORM", "lstat relative to dir_fd did not report a symlink")
            os.unlink("link", dir_fd=fd)
            file_fd = os.open("file", os.O_WRONLY | os.O_CREAT | os.O_EXCL | O_NOFOLLOW, 0o600, dir_fd=fd)
            os.close(file_fd)
            os.link("file", "h", src_dir_fd=fd, dst_dir_fd=fd, follow_symlinks=False)
            os.unlink("h", dir_fd=fd)
            os.unlink("file", dir_fd=fd)
            os.rmdir("c", dir_fd=fd)
            os.rmdir("b", dir_fd=fd)
            if os.listdir(fd) != []:
                raise BrokerError("ERR_PLATFORM", "dir_fd directory listing failed preflight")
            try:
                os.fsync(fd)
            except OSError as exc:
                raise BrokerError("ERR_PLATFORM", f"directory fsync is unavailable ({fs_error_code(exc)})")
        finally:
            os.close(fd)
    except BrokerError:
        raise
    except Exception as exc:
        raise BrokerError("ERR_PLATFORM", f"dir_fd operations are unavailable on this platform/Python ({fs_error_code(exc)})")
    finally:
        try:
            os.rmdir(root)
        except OSError:
            pass


def main():
    if len(sys.argv) == 2 and sys.argv[1] == "--preflight":
        try:
            preflight()
        except BrokerError as exc:
            print(json.dumps({"ok": False, "error": {"code": exc.code, "message": safe_message(exc.message)}}))
            return 1
        print(json.dumps({
            "ok": True,
            "python": sys.version.split()[0],
            "platform": sys.platform,
            "dir_fd": True,
        }))
        return 0
    broker = Broker()
    try:
        preflight()
    except BrokerError as exc:
        print(json.dumps({"id": None, "ok": False, "error": {"code": exc.code, "message": safe_message(exc.message)}}), flush=True)
        return 1
    stdin = sys.stdin.buffer
    stdout = sys.stdout
    try:
        while True:
            line = stdin.readline()
            if not line:
                break
            try:
                request = json.loads(line.decode("utf-8"))
            except Exception:
                stdout.write(json.dumps({"id": None, "ok": False, "error": {"code": "ERR_ARGS", "message": "invalid JSON request"}}) + "\n")
                stdout.flush()
                continue
            if not isinstance(request, dict):
                stdout.write(json.dumps({"id": None, "ok": False, "error": {"code": "ERR_ARGS", "message": "broker request must be a JSON object"}}) + "\n")
                stdout.flush()
                continue
            raw_id = request.get("id")
            req_id = raw_id if isinstance(raw_id, (int, str)) and not isinstance(raw_id, bool) else None
            op = request.get("op")
            handler = getattr(broker, f"op_{op}", None) if isinstance(op, str) else None
            try:
                if handler is None:
                    raise BrokerError("ERR_ARGS", "unknown or invalid broker operation")
                result = handler(request)
                response = {"id": req_id, "ok": True, "result": result}
            except BrokerError as exc:
                response = {"id": req_id, "ok": False, "error": {"code": exc.code, "message": safe_message(exc.message)}}
            except OSError as exc:
                response = {"id": req_id, "ok": False, "error": {"code": fs_error_code(exc), "message": f"filesystem operation failed ({fs_error_code(exc)})"}}
            except Exception as exc:  # never crash the broker without a typed response
                response = {"id": req_id, "ok": False, "error": {"code": "ERR_INTERNAL", "message": f"internal broker error ({type(exc).__name__})"}}
            stdout.write(json.dumps(response) + "\n")
            stdout.flush()
            if op == "shutdown":
                break
    finally:
        broker.close_all()
    return 0


if __name__ == "__main__":
    sys.exit(main())
