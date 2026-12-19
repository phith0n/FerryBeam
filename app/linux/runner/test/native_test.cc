// Unit tests for the Linux runner's code that needs neither a display nor
// Flutter: file_safety.cc, autostart.cc and notifications.cc (against a
// stand-in notification server on a private session bus). Built and run by
// tool/test_linux_native.sh (plain clang++, no test framework) inside the
// build image. Exit code 0 = all passed.

#include <gio/gdesktopappinfo.h>
#include <gio/gio.h>
#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "../autostart.h"
#include "../file_safety.h"
#include "../notifications.h"

namespace {

int failures = 0;

void Check(bool ok, const char* what) {
  printf("%s  %s\n", ok ? "ok  " : "FAIL", what);
  if (!ok) ++failures;
}

void CheckString(const gchar* actual, const gchar* expected,
                 const char* what) {
  bool ok = g_strcmp0(actual, expected) == 0;
  Check(ok, what);
  if (!ok) printf("        got \"%s\", expected \"%s\"\n", actual, expected);
}

gchar* Path(const gchar* folder, const gchar* name) {
  return g_build_filename(folder, name, nullptr);
}

void Write(const gchar* path, const gchar* contents, gssize length = -1) {
  g_file_set_contents(path, contents, length, nullptr);
}

// Runs the main loop until [done] or five seconds have passed.
template <typename F>
bool SpinUntil(F done) {
  gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
  while (!done() && g_get_monotonic_time() < end) {
    if (!g_main_context_iteration(nullptr, FALSE)) g_usleep(1000);
  }
  return done();
}

void Spin(int milliseconds) {
  gint64 end = g_get_monotonic_time() + milliseconds * 1000;
  SpinUntil([&] { return g_get_monotonic_time() >= end; });
}

// ---------------------------------------------------------------- file safety

void TestProgramExtensions() {
  const char* dangerous[] = {
      "a.desktop", "a.sh",      "a.bash",       "a.zsh",       "a.csh",
      "a.ksh",     "a.fish",    "a.run",        "a.bin",       "a.out",
      "a.elf",     "a.appimage", "a.so",        "a.ko",        "a.deb",
      "a.rpm",     "a.snap",    "a.flatpak",    "a.flatpakref", "a.flatpakrepo",
      "a.pkg.tar.zst", "a.jar", "a.jnlp",       "a.exe",       "a.msi",
      "a.com",     "a.scr",     "a.bat",        "a.cmd",       "a.lnk",
      "a.service", "a.py",      "a.pyc",        "a.pl",        "a.rb",
      "a.remmina", "a.rdp",     "a.rdpx",       "a.ica",       "a.iso",
      "a.img",     "Meeting.RDP", "ubuntu-26.04-desktop-amd64.iso",
      "A.SH",      "Setup.AppImage", "/x/y.z/run.Desktop", "invoice.pdf.sh",
      "/files/x.PKG.TAR.ZST", ".sh"};
  for (const char* name : dangerous) {
    g_autofree gchar* label = g_strdup_printf("listed: %s", name);
    Check(file_safety::IsListedProgram(name), label);
  }
  const char* harmless[] = {"a.txt",       "a.pdf",      "photo.jpg",
                            "a.tar.zst",   "a.zst",      "README",
                            "/x/a.sh/b.txt", "a.sh.txt", "a.desktop.bak",
                            "bash",        "a.shx",      "a.py3",
                            "a.rd",        "a.isometric", "a.image",
                            "a.socket",    "a.md"};
  for (const char* name : harmless) {
    g_autofree gchar* label = g_strdup_printf("not listed: %s", name);
    Check(!file_safety::IsListedProgram(name), label);
  }
}

void TestProgramTypes(const gchar* folder) {
  const char* programs[] = {"application/x-executable",
                            "application/x-pie-executable",
                            "application/x-sharedlib",
                            "application/x-shellscript",
                            "application/x-desktop",
                            "application/vnd.appimage",
                            "application/x-ms-dos-executable",
                            "application/vnd.debian.binary-package",
                            "application/x-rpm",
                            "application/vnd.flatpak.ref",
                            "application/x-perl",
                            "text/x-python3",
                            "application/x-remmina",
                            "application/x-ica",
                            "application/x-cd-image",
                            "application/x-raw-disk-image"};
  for (const char* type : programs) {
    g_autofree gchar* label = g_strdup_printf("program type: %s", type);
    Check(file_safety::IsProgramType(type), label);
  }
  // Text formats are documents, although GIO says any text can be run.
  const char* documents[] = {"text/plain", "image/png", "application/pdf",
                             "application/zip", "video/mp4",
                             "application/octet-stream", "text/markdown",
                             "text/csv", "application/json", "text/html",
                             "text/calendar", "text/vcard",
                             "application/x-subrip", "application/xml"};
  for (const char* type : documents) {
    g_autofree gchar* label = g_strdup_printf("not a program type: %s", type);
    Check(!file_safety::IsProgramType(type), label);
  }

  // The content decides when the name does not: an ELF program and a
  // script without extensions, a picture without one.
  static const char elf[] =
      "\x7f" "ELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0\x01\0\0\0";
  g_autofree gchar* program = Path(folder, "program");
  Write(program, elf, sizeof(elf) - 1);
  g_autofree gchar* script = Path(folder, "script");
  Write(script, "#!/bin/sh\necho hello\n");
  static const char png[] = "\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
  g_autofree gchar* picture = Path(folder, "picture");
  Write(picture, png, sizeof(png) - 1);
  g_autofree gchar* notes = Path(folder, "notes.txt");
  Write(notes, "hello\n");

  g_autofree gchar* program_type = file_safety::ContentType(program);
  g_autofree gchar* script_type = file_safety::ContentType(script);
  g_autofree gchar* picture_type = file_safety::ContentType(picture);
  g_autofree gchar* notes_type = file_safety::ContentType(notes);
  printf("        sniffed: %s, %s, %s, %s\n", program_type, script_type,
         picture_type, notes_type);
  Check(file_safety::IsDangerous(program, program_type),
        "dangerous: ELF without extension");
  Check(file_safety::IsDangerous(script, script_type),
        "dangerous: script without extension");
  Check(!file_safety::IsDangerous(picture, picture_type),
        "not dangerous: PNG without extension");
  Check(!file_safety::IsDangerous(notes, notes_type),
        "not dangerous: notes.txt");
  g_autofree gchar* missing = Path(folder, "missing");
  Check(file_safety::ContentType(missing) == nullptr,
        "no content type for a missing file");
}

void TestCheckedPath(const gchar* base) {
  g_autofree gchar* root = Path(base, "files");
  g_autofree gchar* other = Path(base, "files-other");
  g_mkdir(root, 0700);
  g_mkdir(other, 0700);
  g_autofree gchar* sub = Path(root, "sub");
  g_mkdir(sub, 0700);

  g_autofree gchar* inside = Path(sub, "photo.jpg");
  Write(inside, "x");
  g_autofree gchar* outside = Path(other, "x.txt");
  Write(outside, "x");
  g_autofree gchar* partial = Path(root, "big.mp4.fbpart");
  Write(partial, "x");
  g_autofree gchar* partial_upper = Path(root, "big.mp4.FbPart");
  Write(partial_upper, "x");
  g_autofree gchar* link_out = Path(root, "link-out.txt");
  symlink(outside, link_out);
  g_autofree gchar* link_in = Path(other, "link-in.jpg");
  symlink(inside, link_in);
  g_autofree gchar* dangling = Path(root, "dangling");
  g_autofree gchar* nowhere = Path(base, "nowhere");
  symlink(nowhere, dangling);
  g_autofree gchar* dotted = g_strconcat(root, "/sub/../sub/photo.jpg",
                                         nullptr);

  g_autofree gchar* a = file_safety::CheckedPath(inside, root, FALSE);
  CheckString(a, inside, "root: a file inside");
  g_autofree gchar* b = file_safety::CheckedPath(dotted, root, FALSE);
  CheckString(b, inside, "root: .. resolved");
  Check(file_safety::CheckedPath(outside, root, FALSE) == nullptr,
        "root: a file in <root>-other is refused");
  g_autofree gchar* c = file_safety::CheckedPath(outside, root, TRUE);
  CheckString(c, outside, "root: own skips the inside check");
  Check(file_safety::CheckedPath(sub, root, FALSE) == nullptr,
        "root: a folder is refused");
  Check(file_safety::CheckedPath(sub, root, TRUE) == nullptr,
        "root: a folder is refused, own");
  Check(file_safety::CheckedPath(partial, root, FALSE) == nullptr,
        "root: .fbpart is refused");
  Check(file_safety::CheckedPath(partial_upper, root, TRUE) == nullptr,
        "root: .FbPart is refused, own");
  Check(file_safety::CheckedPath(link_out, root, FALSE) == nullptr,
        "root: a link inside pointing outside is refused");
  g_autofree gchar* d = file_safety::CheckedPath(link_in, root, FALSE);
  CheckString(d, inside, "root: a link outside pointing inside resolves");
  Check(file_safety::CheckedPath(dangling, root, TRUE) == nullptr,
        "root: a dangling link is refused");
  Check(file_safety::CheckedPath("files/sub/photo.jpg", root, TRUE) ==
            nullptr,
        "root: a relative path is refused");
  Check(file_safety::CheckedPath(inside, nullptr, TRUE) == nullptr,
        "root: nothing before setFilesRoot");
  Check(file_safety::CheckedPath(nullptr, root, TRUE) == nullptr,
        "root: no path");
  Check(file_safety::CheckedPath(root, root, FALSE) == nullptr,
        "root: the root itself is refused");
}

// ------------------------------------------------------------------ autostart

void TestQuoting() {
  struct {
    const char* in;
    const char* out;
  } cases[] = {
      {"/opt/ferrybeam/ferrybeam", "\"/opt/ferrybeam/ferrybeam\""},
      {"/home/a b/x", "\"/home/a b/x\""},
      {"/a\"b", "\"/a\\\"b\""},
      {"/a`b$c\\d", "\"/a\\`b\\$c\\\\d\""},
      {"/100%/x", "\"/100%%/x\""},
      {"/ü/日本", "\"/ü/日本\""},
  };
  for (const auto& c : cases) {
    g_autofree gchar* quoted = autostart::QuoteExecArgument(c.in);
    g_autofree gchar* label = g_strdup_printf("quote: %s", c.in);
    CheckString(quoted, c.out, label);
  }
}

// Writes the autostart entry for a program at an awkward path, then has
// GLib's desktop-entry launcher (what desktop sessions use) start it: the
// program must get exactly its own path and --minimized.
void TestAutostart(const gchar* base) {
  g_autofree gchar* config = Path(base, "config");
  g_setenv("XDG_CONFIG_HOME", config, TRUE);
  const gchar* id = "app.ferrybeam.test";

  g_autofree gchar* expected =
      Path(config, "autostart/app.ferrybeam.test.desktop");
  g_autofree gchar* path = autostart::FilePath(id);
  CheckString(path, expected, "autostart: path under XDG_CONFIG_HOME");
  g_setenv("XDG_CONFIG_HOME", "relative/config", TRUE);
  g_autofree gchar* fallback = autostart::FilePath(id);
  g_autofree gchar* home_expected = g_build_filename(
      g_get_home_dir(), ".config/autostart/app.ferrybeam.test.desktop",
      nullptr);
  CheckString(fallback, home_expected,
              "autostart: a relative XDG_CONFIG_HOME is ignored");
  g_setenv("XDG_CONFIG_HOME", config, TRUE);

  Check(!autostart::IsEnabled(id), "autostart: off without a file");
  Check(autostart::SetEnabled(id, "Test", "/x", FALSE, nullptr),
        "autostart: deleting a missing file succeeds");

  // No '%' here: GLib checks that the program exists before it expands
  // field codes, so it never starts an entry whose path contains '%'
  // (the quoting itself is covered by TestQuoting).
  g_autofree gchar* weird = Path(base, "we \"ird $dir`/a\\b 'c");
  g_mkdir_with_parents(weird, 0700);
  g_autofree gchar* program = Path(weird, "run me");
  g_autofree gchar* output = Path(base, "launched.txt");
  g_autofree gchar* script = g_strdup_printf(
      "#!/bin/sh\nfor a in \"$0\" \"$@\"; do printf '%%s\\n' \"$a\"; done > "
      "'%s'\n",
      output);
  Write(program, script);
  g_chmod(program, 0700);

  g_autoptr(GError) error = nullptr;
  Check(autostart::SetEnabled(id, "Test App", program, TRUE, &error),
        "autostart: written");
  Check(autostart::IsEnabled(id), "autostart: on");

  g_autoptr(GKeyFile) entry = g_key_file_new();
  g_key_file_load_from_file(entry, path, G_KEY_FILE_NONE, nullptr);
  g_autofree gchar* type =
      g_key_file_get_string(entry, "Desktop Entry", "Type", nullptr);
  g_autofree gchar* name =
      g_key_file_get_string(entry, "Desktop Entry", "Name", nullptr);
  g_autofree gchar* icon =
      g_key_file_get_string(entry, "Desktop Entry", "Icon", nullptr);
  CheckString(type, "Application", "autostart: Type");
  CheckString(name, "Test App", "autostart: Name");
  CheckString(icon, id, "autostart: Icon is the application ID");
  Check(g_key_file_get_boolean(entry, "Desktop Entry",
                               "X-GNOME-Autostart-enabled", nullptr),
        "autostart: X-GNOME-Autostart-enabled");

  g_autoptr(GDesktopAppInfo) app = g_desktop_app_info_new_from_filename(path);
  Check(app != nullptr, "autostart: GLib reads the entry");
  if (app != nullptr) {
    g_autoptr(GError) launch_error = nullptr;
    Check(g_app_info_launch(G_APP_INFO(app), nullptr, nullptr, &launch_error),
          "autostart: GLib starts the entry");
    SpinUntil([&] { return g_file_test(output, G_FILE_TEST_EXISTS); });
    Spin(200);
    g_autofree gchar* launched = nullptr;
    g_file_get_contents(output, &launched, nullptr, nullptr);
    g_autofree gchar* want = g_strdup_printf("%s\n--minimized\n", program);
    CheckString(launched, want, "autostart: started with its path and "
                                "--minimized, nothing else");
  }

  g_autofree gchar* hidden = g_strdup_printf(
      "[Desktop Entry]\nType=Application\nExec=x\nHidden=true\n");
  Write(path, hidden);
  Check(!autostart::IsEnabled(id), "autostart: off with Hidden=true");
  Check(autostart::SetEnabled(id, "Test App", program, TRUE, nullptr),
        "autostart: written over a hidden entry");
  Check(autostart::IsEnabled(id), "autostart: on again");
  Check(autostart::SetEnabled(id, "Test App", program, FALSE, nullptr),
        "autostart: deleted");
  Check(!g_file_test(path, G_FILE_TEST_EXISTS), "autostart: file gone");
}

// -------------------------------------------------------------- notifications

void TestCut() {
  g_autofree gchar* a = fb_cut_utf8("héllo", 2);
  CheckString(a, "hé", "cut: two characters, one of them two bytes");
  g_autofree gchar* b = fb_cut_utf8("日本語テキスト", 3);
  CheckString(b, "日本語", "cut: three-byte characters");
  g_autofree gchar* c = fb_cut_utf8("a😀b", 2);
  CheckString(c, "a😀", "cut: a four-byte character stays whole");
  g_autofree gchar* d = fb_cut_utf8("short", 200);
  CheckString(d, "short", "cut: shorter text unchanged");
  g_autofree gchar* e = fb_cut_utf8(nullptr, 10);
  CheckString(e, "", "cut: null is empty");
  g_autofree gchar* f = fb_cut_utf8("ok\xff\xfe" "end", 100);
  Check(g_utf8_validate(f, -1, nullptr), "cut: invalid bytes made valid");
  Check(g_str_has_prefix(f, "ok") && g_str_has_suffix(f, "end"),
        "cut: valid parts kept");
  g_autofree gchar* g = fb_cut_utf8("\xe6\x97", 10);
  Check(g_utf8_validate(g, -1, nullptr),
        "cut: a truncated sequence made valid");
}

// A stand-in for the desktop's notification server.
struct Server {
  GDBusConnection* connection = nullptr;
  guint registration = 0;
  gboolean markup = TRUE;
  int capability_calls = 0;
  int notify_calls = 0;
  guint32 next_id = 1;
  GVariant* last = nullptr;  // the last Notify's parameters
  guint32 last_id = 0;
};

const char kIntrospection[] =
    "<node><interface name='org.freedesktop.Notifications'>"
    "<method name='GetCapabilities'><arg type='as' direction='out'/></method>"
    "<method name='Notify'>"
    "<arg type='s' direction='in'/><arg type='u' direction='in'/>"
    "<arg type='s' direction='in'/><arg type='s' direction='in'/>"
    "<arg type='s' direction='in'/><arg type='as' direction='in'/>"
    "<arg type='a{sv}' direction='in'/><arg type='i' direction='in'/>"
    "<arg type='u' direction='out'/></method>"
    "</interface></node>";

void ServerMethod(GDBusConnection*, const gchar*, const gchar*, const gchar*,
                  const gchar* method, GVariant* parameters,
                  GDBusMethodInvocation* invocation, gpointer data) {
  Server* server = static_cast<Server*>(data);
  if (g_strcmp0(method, "GetCapabilities") == 0) {
    server->capability_calls++;
    GVariantBuilder caps;
    g_variant_builder_init(&caps, G_VARIANT_TYPE("as"));
    g_variant_builder_add(&caps, "s", "body");
    g_variant_builder_add(&caps, "s", "actions");
    if (server->markup) g_variant_builder_add(&caps, "s", "body-markup");
    g_dbus_method_invocation_return_value(invocation,
                                          g_variant_new("(as)", &caps));
    return;
  }
  server->notify_calls++;
  g_clear_pointer(&server->last, g_variant_unref);
  server->last = g_variant_ref(parameters);
  guint32 replaces = 0;
  g_variant_get_child(parameters, 1, "u", &replaces);
  server->last_id = replaces != 0 ? replaces : server->next_id++;
  g_dbus_method_invocation_return_value(invocation,
                                        g_variant_new("(u)", server->last_id));
}

// A blocking call whose answer does not matter (tests only).
void CallSync(GDBusConnection* connection, const gchar* destination,
              const gchar* path, const gchar* interface, const gchar* method,
              GVariant* parameters) {
  GVariant* reply = g_dbus_connection_call_sync(
      connection, destination, path, interface, method, parameters, nullptr,
      G_DBUS_CALL_FLAGS_NONE, -1, nullptr, nullptr);
  if (reply != nullptr) g_variant_unref(reply);
}

GDBusConnection* Connect() {
  const gchar* address = g_getenv("DBUS_SESSION_BUS_ADDRESS");
  return g_dbus_connection_new_for_address_sync(
      address,
      static_cast<GDBusConnectionFlags>(
          G_DBUS_CONNECTION_FLAGS_AUTHENTICATION_CLIENT |
          G_DBUS_CONNECTION_FLAGS_MESSAGE_BUS_CONNECTION),
      nullptr, nullptr, nullptr);
}

void StartServer(Server* server) {
  server->connection = Connect();
  g_autoptr(GDBusNodeInfo) node =
      g_dbus_node_info_new_for_xml(kIntrospection, nullptr);
  static const GDBusInterfaceVTable vtable = {ServerMethod, nullptr, nullptr,
                                              {}};
  server->registration = g_dbus_connection_register_object(
      server->connection, "/org/freedesktop/Notifications",
      node->interfaces[0], &vtable, server, nullptr, nullptr);
  CallSync(server->connection, "org.freedesktop.DBus", "/org/freedesktop/DBus",
           "org.freedesktop.DBus", "RequestName",
           g_variant_new("(su)", "org.freedesktop.Notifications", 4u));
}

void Emit(Server* server, const gchar* signal, GVariant* parameters) {
  g_dbus_connection_emit_signal(server->connection, nullptr,
                                "/org/freedesktop/Notifications",
                                "org.freedesktop.Notifications", signal,
                                parameters, nullptr);
  g_dbus_connection_flush_sync(server->connection, nullptr, nullptr);
}

struct Activation {
  int count = 0;
  gchar* target = nullptr;
  gchar* token = nullptr;
};

void Activated(const gchar* target, const gchar* token, gpointer data) {
  Activation* activation = static_cast<Activation*>(data);
  activation->count++;
  g_free(activation->target);
  g_free(activation->token);
  activation->target = g_strdup(target);
  activation->token = g_strdup(token);
}

// Lets signals already sent reach the client: a round trip to the server
// on the client's connection, then the main loop.
void Settle(GDBusConnection* client) {
  CallSync(client, "org.freedesktop.Notifications",
           "/org/freedesktop/Notifications", "org.freedesktop.DBus.Peer",
           "Ping", nullptr);
  Spin(50);
}

// Waits until the server has had [count] Notify calls and the client has
// its answers.
bool WaitNotify(Server* server, GDBusConnection* client, int count) {
  bool reached = SpinUntil([&] { return server->notify_calls >= count; });
  Settle(client);
  return reached && server->notify_calls == count;
}

void TestNotifications() {
  if (g_getenv("DBUS_SESSION_BUS_ADDRESS") == nullptr) {
    Check(false, "notifications: needs a session bus (dbus-run-session)");
    return;
  }
  Server server;
  StartServer(&server);
  g_autoptr(GDBusConnection) client = Connect();
  Activation activation;
  g_autoptr(FbNotifications) notifications = fb_notifications_new(
      client, "FerryBeam Test", "app.test", "/opt/fb/data/icons/app.test.png",
      Activated, &activation);

  GString* long_title = g_string_new(nullptr);
  for (int i = 0; i < 250; i++) g_string_append(long_title, "é");
  fb_notifications_show(notifications, TRUE, 7, long_title->str,
                        "<b>hi</b> & <a href='x'>", "with:abc", "Open");
  g_string_free(long_title, TRUE);
  Check(WaitNotify(&server, client, 1),
        "notify: reaches the server");
  if (server.last == nullptr) return;
  guint32 first_id = server.last_id;
  {
    const gchar *app, *icon, *summary, *body;
    guint32 replaces;
    gint32 timeout;
    g_autofree const gchar** actions = nullptr;
    g_autoptr(GVariant) hints = nullptr;
    g_variant_get(server.last, "(&su&s&s&s^a&s@a{sv}i)", &app, &replaces,
                  &icon, &summary, &body, &actions, &hints, &timeout);
    CheckString(app, "FerryBeam Test", "notify: app name");
    Check(replaces == 0, "notify: first one replaces nothing");
    CheckString(icon, "/opt/fb/data/icons/app.test.png", "notify: icon path");
    Check(g_utf8_strlen(summary, -1) == 200, "notify: title cut to 200");
    CheckString(body,
                "&lt;b&gt;hi&lt;/b&gt; &amp; &lt;a href=&apos;x&apos;&gt;",
                "notify: body escaped for a markup server");
    Check(actions != nullptr &&
              g_strv_length(const_cast<gchar**>(actions)) == 2 &&
              g_strcmp0(actions[0], "default") == 0 &&
              g_strcmp0(actions[1], "Open") == 0,
          "notify: actions [default, label]");
    const gchar* entry = nullptr;
    guchar urgency = 0;
    Check(g_variant_lookup(hints, "desktop-entry", "&s", &entry) &&
              g_strcmp0(entry, "app.test") == 0,
          "notify: desktop-entry hint");
    Check(g_variant_lookup(hints, "urgency", "y", &urgency) && urgency == 1,
          "notify: urgency hint is a byte, 1");
    Check(timeout == -1, "notify: server's default timeout");
  }

  // Same conversation: replaces the first. Another one: a new notification.
  fb_notifications_show(notifications, TRUE, 7, "t", "b", "with:abc",
                        "Open");
  Check(WaitNotify(&server, client, 2), "notify: again");
  guint32 replaces = 0;
  g_variant_get_child(server.last, 1, "u", &replaces);
  Check(replaces == first_id, "notify: same id replaces the previous one");
  fb_notifications_show(notifications, TRUE, 8, "t", "b", nullptr, "Open");
  Check(WaitNotify(&server, client, 3), "notify: other");
  guint32 second_id = server.last_id;
  g_variant_get_child(server.last, 1, "u", &replaces);
  Check(replaces == 0, "notify: another id replaces nothing");
  Check(server.capability_calls == 1, "notify: capabilities asked once");

  // A click: the token arrives first, then the action.
  Emit(&server, "ActivationToken", g_variant_new("(us)", first_id, "tok-1"));
  Emit(&server, "ActionInvoked", g_variant_new("(us)", first_id, "default"));
  Check(SpinUntil([&] { return activation.count == 1; }),
        "click: reported once");
  CheckString(activation.target, "with:abc", "click: target");
  CheckString(activation.token, "tok-1", "click: activation token");
  Emit(&server, "ActionInvoked", g_variant_new("(us)", second_id, "default"));
  Check(SpinUntil([&] { return activation.count == 2; }),
        "click: without a target");
  Check(activation.target == nullptr && activation.token == nullptr,
        "click: no target, no token");
  Emit(&server, "ActionInvoked", g_variant_new("(us)", 9999u, "default"));
  Emit(&server, "ActionInvoked", g_variant_new("(us)", first_id, "other"));
  Settle(client);
  Check(activation.count == 2, "click: unknown ids and other actions ignored");

  // Closed: forgotten, the next one for the conversation is new.
  Emit(&server, "NotificationClosed", g_variant_new("(uu)", first_id, 2u));
  Settle(client);
  Emit(&server, "ActionInvoked", g_variant_new("(us)", first_id, "default"));
  Settle(client);
  Check(activation.count == 2, "closed: clicks no longer reported");
  fb_notifications_show(notifications, TRUE, 7, "t", "b", "with:abc",
                        "Open");
  Check(WaitNotify(&server, client, 4), "notify: after close");
  g_variant_get_child(server.last, 1, "u", &replaces);
  Check(replaces == 0, "closed: the next one replaces nothing");

  // At most 64 remembered: the oldest is forgotten.
  guint32 oldest = server.last_id;
  for (int i = 0; i < 70; i++) {
    fb_notifications_show(notifications, TRUE, 100 + i, "t", "b", "with:x",
                          "Open");
  }
  Check(WaitNotify(&server, client, 74),
        "limit: 70 more shown");
  Emit(&server, "ActionInvoked", g_variant_new("(us)", oldest, "default"));
  Emit(&server, "ActionInvoked", g_variant_new("(us)", server.last_id,
                                               "default"));
  Check(SpinUntil([&] { return activation.count == 3; }), "limit: newest kept");
  Settle(client);
  Check(activation.count == 3, "limit: oldest forgotten");

  // Without an id: always a new notification, and its click still counts.
  fb_notifications_show(notifications, FALSE, 0, "t", "b", "with:n1", "Open");
  Check(WaitNotify(&server, client, 75), "no id: shown");
  g_variant_get_child(server.last, 1, "u", &replaces);
  Check(replaces == 0, "no id: replaces nothing");
  fb_notifications_show(notifications, FALSE, 0, "t", "b", "with:n2", "Open");
  Check(WaitNotify(&server, client, 76), "no id: shown again");
  g_variant_get_child(server.last, 1, "u", &replaces);
  Check(replaces == 0, "no id: the second one replaces nothing either");
  Emit(&server, "ActionInvoked", g_variant_new("(us)", server.last_id,
                                               "default"));
  Check(SpinUntil([&] { return activation.count == 4; }), "no id: click");
  CheckString(activation.target, "with:n2", "no id: click target");

  // A server without body-markup gets the body as it is.
  g_autoptr(FbNotifications) plain = fb_notifications_new(
      client, "FerryBeam Test", "app.test", "/icon.png", Activated,
      &activation);
  server.markup = FALSE;
  fb_notifications_show(plain, TRUE, 1, "<t>", "<b>&", nullptr, "Open");
  Check(WaitNotify(&server, client, 77),
        "plain: reaches the server");
  const gchar* summary = nullptr;
  const gchar* body = nullptr;
  g_variant_get_child(server.last, 3, "&s", &summary);
  g_variant_get_child(server.last, 4, "&s", &body);
  CheckString(body, "<b>&", "plain: body as written");
  CheckString(summary, "<t>", "plain: title never escaped");

  // No server: nothing shown, nothing breaks, and a server that starts
  // later is asked again.
  g_dbus_connection_unregister_object(server.connection, server.registration);
  CallSync(server.connection, "org.freedesktop.DBus", "/org/freedesktop/DBus",
           "org.freedesktop.DBus", "ReleaseName",
           g_variant_new("(s)", "org.freedesktop.Notifications"));
  g_autoptr(FbNotifications) lonely = fb_notifications_new(
      client, "FerryBeam Test", "app.test", "/icon.png", Activated,
      &activation);
  fb_notifications_show(lonely, TRUE, 1, "t", "b", nullptr, "Open");
  fb_notifications_show(lonely, TRUE, 2, "t", "b", nullptr, "Open");
  Spin(300);
  int calls = server.notify_calls;
  StartServer(&server);
  fb_notifications_show(lonely, TRUE, 3, "t", "b", nullptr, "Open");
  Check(WaitNotify(&server, client, calls + 1),
        "no server: asked again once there is one");

  // Disposed with a call on its way: nothing runs afterwards.
  fb_notifications_show(lonely, TRUE, 4, "t", "b", nullptr, "Open");
  g_clear_object(&lonely);
  Spin(200);
  Check(true, "dispose: a pending call after dispose is harmless");

  // No session bus at all.
  g_autoptr(FbNotifications) nobus = fb_notifications_new(
      nullptr, "FerryBeam Test", "app.test", "/icon.png", Activated,
      &activation);
  fb_notifications_show(nobus, TRUE, 1, "t", "b", nullptr, "Open");
  Check(true, "no bus: show is a no-op");

  g_free(activation.target);
  g_free(activation.token);
  g_clear_pointer(&server.last, g_variant_unref);
}

}  // namespace

int main() {
  g_autofree gchar* base = g_dir_make_tmp("fb-native-test-XXXXXX", nullptr);
  // A real path: /tmp may be a link, and CheckedPath compares real paths.
  char* real = realpath(base, nullptr);
  g_autofree gchar* folder = g_strdup(real);
  free(real);

  TestProgramExtensions();
  TestProgramTypes(folder);
  TestCheckedPath(folder);
  TestQuoting();
  TestAutostart(folder);
  TestCut();
  TestNotifications();

  g_autoptr(GFile) dir = g_file_new_for_path(folder);
  // Remove the scratch folder (plain recursion; no shell).
  struct Remove {
    static void Tree(GFile* file) {
      g_autoptr(GFileEnumerator) children = g_file_enumerate_children(
          file, G_FILE_ATTRIBUTE_STANDARD_NAME,
          G_FILE_QUERY_INFO_NOFOLLOW_SYMLINKS, nullptr, nullptr);
      if (children != nullptr) {
        GFile* child = nullptr;
        while (g_file_enumerator_iterate(children, nullptr, &child, nullptr,
                                         nullptr) &&
               child != nullptr) {
          Tree(child);
        }
      }
      g_file_delete(file, nullptr, nullptr);
    }
  };
  Remove::Tree(dir);

  printf("%d failure(s)\n", failures);
  return failures == 0 ? 0 : 1;
}
