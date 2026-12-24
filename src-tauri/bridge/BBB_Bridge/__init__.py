# BBB_Bridge v0.6.0 - Ableton Live Remote Script for BBB Extension
# Single-threaded, non-blocking UDP server (127.0.0.1:41955) running safely on Live's main thread.

from __future__ import absolute_import, unicode_literals
import errno
import json
import socket
import time

try:
    from _Framework.ControlSurface import ControlSurface
except ImportError:
    from ableton.v2.control_surface import ControlSurface

BRIDGE_VERSION = "0.6.0"
UDP_HOST = "127.0.0.1"
UDP_PORT = 41955
MAX_PACKETS_PER_TICK = 16
MAX_BROWSER_ENTRIES = 8000

SKIP_USER_LIB_FOLDERS = set([
    "samples",
    "clips",
    "projects",
    "backup",
    "ableton project info",
    "ableton folder info",
    "remote scripts",
    "grooves",
    "templates",
])

SKIP_FILE_EXTS = (
    ".wav", ".aif", ".aiff", ".mp3", ".flac", ".ogg",
    ".als", ".alc", ".mid", ".asd", ".png", ".jpg", ".jpeg", ".txt", ".pdf",
)

STRIP_EXTS = (
    ".vstpreset",
    ".aupreset",
    ".fxp",
    ".adg",
    ".adv",
    ".amxd",
    ".vst3",
    ".component",
    ".dll",
    ".vst",
)


def _strip_ext(name):
    low = name.lower()
    for ext in STRIP_EXTS:
        if low.endswith(ext):
            return name[: len(name) - len(ext)].strip()
    return name.strip()


def _safe_children(item):
    try:
        ch = getattr(item, "children", None)
        if ch is None:
            return []
        return list(ch)
    except Exception:
        return []


class BBBBridge(ControlSurface):
    def __init__(self, c_instance):
        super(BBBBridge, self).__init__(c_instance)
        self._running = True
        self._sock = None
        self._cache = None
        self._cache_by_uri = {}
        self._cache_time = 0.0
        self._live_version = self._read_live_version()

        self._start_udp_socket()
        try:
            self.schedule_message(1, self._poll_tick)
        except Exception:
            pass
        try:
            self.show_message("BBB Bridge v{} ready".format(BRIDGE_VERSION))
            self.log_message("BBB_Bridge v{}: listening on {}:{}".format(BRIDGE_VERSION, UDP_HOST, UDP_PORT))
        except Exception:
            pass

    def _read_live_version(self):
        try:
            app = self.application()
            return "{}.{}.{}".format(
                app.get_major_version(),
                app.get_minor_version(),
                app.get_bugfix_version(),
            )
        except Exception:
            return "Live"

    def _log(self, msg):
        try:
            self.log_message("BBB_Bridge: {}".format(msg))
        except Exception:
            pass

    def _start_udp_socket(self):
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            sock.bind((UDP_HOST, UDP_PORT))
            sock.setblocking(False)
            self._sock = sock
        except Exception as e:
            self._log("UDP bind failed: {}".format(e))
            self._sock = None

    def _send_reply(self, addr, obj):
        if self._sock is None:
            return
        try:
            raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self._sock.sendto(raw, addr)
        except Exception as e:
            self._log("UDP send failed: {}".format(e))

    def _poll_tick(self):
        if not self._running:
            return
        self._poll_udp()
        try:
            self.schedule_message(1, self._poll_tick)
        except Exception:
            pass

    def update_display(self):
        super(BBBBridge, self).update_display()
        self._poll_udp()

    def _poll_udp(self):
        if self._sock is None or not self._running:
            return
        handled = 0
        while handled < MAX_PACKETS_PER_TICK:
            try:
                data, addr = self._sock.recvfrom(65535)
            except socket.error as e:
                err_no = getattr(e, "errno", None)
                if err_no in (errno.EWOULDBLOCK, errno.EAGAIN, 10035, 10054):
                    break
                break
            except Exception:
                break

            handled += 1
            try:
                payload = json.loads(data.decode("utf-8", "replace"))
            except Exception as e:
                self._send_reply(addr, {"ok": False, "error": "invalid_json: {}".format(e)})
                continue

            try:
                res = self._handle_command(payload)
            except Exception as e:
                self._log("Command error: {}".format(e))
                res = {"ok": False, "error": str(e)}
            self._send_reply(addr, res)

    def _handle_command(self, payload):
        cmd = payload.get("cmd", "")
        if cmd == "ping":
            return {
                "ok": True,
                "bridge_version": BRIDGE_VERSION,
                "live_version": self._live_version,
            }
        if cmd == "refresh_cache":
            self._cache = None
            self._cache_by_uri = {}
            entries = self._get_browser_entries(force_refresh=True)
            return {"ok": True, "count": len(entries)}
        if cmd == "search":
            return self._cmd_search(payload)
        if cmd == "load":
            return self._cmd_load_item(payload)
        return {"ok": False, "error": "unknown_cmd"}

    def _get_browser_entries(self, force_refresh=False):
        now = time.time()
        if not force_refresh and self._cache is not None and (now - self._cache_time) < 240.0:
            return self._cache

        app = self.application()
        browser = app.browser
        entries = []
        by_uri = {}

        roots = [
            ("plugins", getattr(browser, "plugins", None), 4, False),
            ("audio_effects", getattr(browser, "audio_effects", None), 2, False),
            ("instruments", getattr(browser, "instruments", None), 2, False),
            ("midi_effects", getattr(browser, "midi_effects", None), 2, False),
            ("max_for_live", getattr(browser, "max_for_live", None), 3, False),
            ("drums", getattr(browser, "drums", None), 2, False),
            ("colors", getattr(browser, "colors", None), 2, False),
            ("user_library", getattr(browser, "user_library", None), 4, True),
        ]

        for root_name, root_item, max_depth, skip_samples in roots:
            if root_item is None or len(entries) >= MAX_BROWSER_ENTRIES:
                continue
            self._walk_browser(
                root_item,
                root_name=root_name,
                ancestors=[],
                parent_loadable=False,
                depth=max_depth,
                skip_samples=skip_samples,
                out=entries,
                by_uri=by_uri,
            )

        self._cache = entries
        self._cache_by_uri = by_uri
        self._cache_time = now
        return entries

    def _walk_browser(self, item, root_name, ancestors, parent_loadable, depth, skip_samples, out, by_uri):
        if len(out) >= MAX_BROWSER_ENTRIES:
            return
        children = _safe_children(item)
        for child in children:
            if len(out) >= MAX_BROWSER_ENTRIES:
                return
            try:
                name = getattr(child, "name", "") or ""
                uri = getattr(child, "uri", "") or ""
                is_loadable = bool(getattr(child, "is_loadable", False))
                is_folder = bool(getattr(child, "is_folder", False))
            except Exception:
                continue

            low_name = name.lower()
            if skip_samples and is_folder and not is_loadable and low_name in SKIP_USER_LIB_FOLDERS:
                continue
            if low_name.endswith(SKIP_FILE_EXTS):
                continue

            if is_loadable:
                entry = {
                    "item": child,
                    "name": name,
                    "clean_name": _strip_ext(name),
                    "uri": uri,
                    "root": root_name,
                    "ancestors": list(ancestors),
                    "is_nested_preset": parent_loadable,
                }
                out.append(entry)
                if uri and uri not in by_uri:
                    by_uri[uri] = entry

            if is_folder and depth > 1:
                next_anc = ancestors + [name] if name else ancestors
                self._walk_browser(
                    child,
                    root_name=root_name,
                    ancestors=next_anc,
                    parent_loadable=(parent_loadable or is_loadable),
                    depth=depth - 1,
                    skip_samples=skip_samples,
                    out=out,
                    by_uri=by_uri,
                )

    def _score_entry(self, entry, query, label, dev_id, vendor):
        q_low = query.lower().strip()
        l_low = label.lower().strip()
        name_low = entry["name"].lower().strip()
        clean_low = entry["clean_name"].lower().strip()
        uri_low = entry["uri"].lower()
        anc_low = " / ".join(entry["ancestors"]).lower()
        root = entry["root"]
        is_nested = entry["is_nested_preset"]

        score = 0

        if dev_id:
            dev_low = dev_id.lower().strip()
            uuid_part = dev_low.rsplit(":", 1)[-1]
            if dev_low in uri_low or (len(uuid_part) >= 16 and uuid_part in uri_low):
                score += 10000

        if q_low:
            if name_low == q_low or clean_low == q_low:
                score += 1000
            elif name_low.startswith(q_low) or clean_low.startswith(q_low):
                score += 650
            elif q_low in name_low or q_low in clean_low:
                score += 420
            else:
                tokens = [t for t in q_low.split() if t]
                if len(tokens) >= 2 and all((t in clean_low or t in anc_low) for t in tokens):
                    score += 320

        if score == 0 and l_low and l_low != q_low:
            if name_low == l_low or clean_low == l_low:
                score += 850
            elif clean_low.startswith(l_low):
                score += 500
            elif l_low in clean_low:
                score += 300

        if score == 0:
            return 0

        if dev_id:
            if root == "plugins":
                score += 220
            if is_nested:
                score -= 260
        else:
            if not is_nested:
                score += 60
            if root in ("plugins", "audio_effects", "instruments", "midi_effects", "max_for_live"):
                score += 50
            elif root == "colors":
                score += 40
            elif root == "user_library":
                score += 30

        if vendor:
            v_low = vendor.lower().strip()
            if v_low and (v_low in anc_low or v_low in uri_low):
                score += 120

        if "vst3" in anc_low or "vst3" in uri_low:
            score += 35
        elif "au" in anc_low or "audiounit" in uri_low:
            score += 20

        if "fx" not in q_low:
            if clean_low.endswith(" fx") or clean_low.endswith("fx"):
                score -= 90

        score -= min(len(clean_low), 80) * 0.25
        return score

    def _find_candidates(self, query, label, dev_id, vendor, force_refresh=False):
        entries = self._get_browser_entries(force_refresh=force_refresh)
        scored = []
        seen_uris = set()

        for entry in entries:
            sc = self._score_entry(entry, query, label, dev_id, vendor)
            if sc > 0:
                key = entry["uri"] or (entry["root"] + ":" + entry["name"])
                if key in seen_uris:
                    continue
                seen_uris.add(key)
                scored.append((sc, entry))

        scored.sort(key=lambda pair: (-pair[0], len(pair[1]["clean_name"]), pair[1]["name"].lower()))
        return [pair[1] for pair in scored]

    def _cmd_search(self, payload):
        query = (payload.get("query") or "").strip()
        limit = int(payload.get("limit") or 30)
        if limit < 1:
            limit = 1
        if limit > 50:
            limit = 50
        if not query:
            return {"ok": True, "items": []}

        candidates = self._find_candidates(query, "", "", "", force_refresh=False)
        items = []
        for c in candidates[:limit]:
            sub = " / ".join(c["ancestors"][-2:]) if c["ancestors"] else c["root"]
            items.append({
                "name": c["clean_name"],
                "uri": c["uri"],
                "root": c["root"],
                "sub": sub,
            })
        return {"ok": True, "items": items}

    def _cmd_load_item(self, payload):
        uri = (payload.get("uri") or "").strip()
        query = (payload.get("query") or "").strip()
        label = (payload.get("label") or "").strip()
        dev_id = (payload.get("dev_id") or "").strip()
        vendor = (payload.get("vendor") or "").strip()
        result_index = int(payload.get("result_index") or 1)
        if result_index < 1:
            result_index = 1

        if not uri and not query and not dev_id:
            return {"ok": False, "error": "empty_query"}

        t0 = time.time()
        browser = self.application().browser

        # 1. Exact URI direct load (zero ambiguity!)
        if uri:
            self._get_browser_entries(force_refresh=False)
            target = self._cache_by_uri.get(uri)
            if target is None:
                self._get_browser_entries(force_refresh=True)
                target = self._cache_by_uri.get(uri)
            if target is not None:
                try:
                    browser.load_item(target["item"])
                    elapsed_ms = int((time.time() - t0) * 1000)
                    try:
                        self.show_message("BBB: {}".format(target["clean_name"]))
                    except Exception:
                        pass
                    return {
                        "ok": True,
                        "loaded": target["clean_name"],
                        "uri": target["uri"],
                        "root": target["root"],
                        "elapsed_ms": elapsed_ms,
                    }
                except Exception:
                    # Stale item -> refresh once and retry
                    self._get_browser_entries(force_refresh=True)
                    target = self._cache_by_uri.get(uri)
                    if target is not None:
                        browser.load_item(target["item"])
                        elapsed_ms = int((time.time() - t0) * 1000)
                        return {
                            "ok": True,
                            "loaded": target["clean_name"],
                            "uri": target["uri"],
                            "root": target["root"],
                            "elapsed_ms": elapsed_ms,
                        }

        # 2. dev_id / query ranked search
        candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=False)
        if not candidates:
            candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=True)

        if not candidates:
            try:
                self.show_message("BBB: '{}' not found".format(query or label))
            except Exception:
                pass
            return {"ok": False, "error": "not_found"}

        idx = min(result_index - 1, len(candidates) - 1)
        target = candidates[idx]

        try:
            browser.load_item(target["item"])
        except Exception:
            candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=True)
            if not candidates:
                return {"ok": False, "error": "stale_not_found"}
            idx = min(result_index - 1, len(candidates) - 1)
            target = candidates[idx]
            browser.load_item(target["item"])

        elapsed_ms = int((time.time() - t0) * 1000)
        try:
            self.show_message("BBB: {}".format(target["clean_name"]))
        except Exception:
            pass
        return {
            "ok": True,
            "loaded": target["clean_name"],
            "uri": target["uri"],
            "root": target["root"],
            "elapsed_ms": elapsed_ms,
        }

    def disconnect(self):
        self._running = False
        if self._sock is not None:
            try:
                self._sock.close()
            except Exception:
                pass
            self._sock = None
        super(BBBBridge, self).disconnect()


def create_instance(c_instance):
    return BBBBridge(c_instance)
