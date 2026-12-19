#include "received_files.h"

#include <errno.h>
#include <glib/gstdio.h>
#include <stdlib.h>

#include "file_safety.h"

struct _ReceivedFiles {
  GtkWindow* window;
  // Real path of `<data dir>/files`; null until setFilesRoot.
  gchar* root;
};

namespace {

const gchar* string_arg(FlValue* args, const gchar* key) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return nullptr;
  }
  FlValue* value = fl_value_lookup_string(args, key);
  if (value == nullptr || fl_value_get_type(value) != FL_VALUE_TYPE_STRING) {
    return nullptr;
  }
  return fl_value_get_string(value);
}

gboolean bool_arg(FlValue* args, const gchar* key) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return FALSE;
  }
  FlValue* value = fl_value_lookup_string(args, key);
  return value != nullptr && fl_value_get_type(value) == FL_VALUE_TYPE_BOOL &&
         fl_value_get_bool(value);
}

void respond(FlMethodCall* method_call, FlValue* result) {
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond_success(method_call, result, &error)) {
    g_warning("Failed to send a response: %s", error->message);
  }
}

void respond_string(FlMethodCall* method_call, const gchar* answer) {
  g_autoptr(FlValue) result = fl_value_new_string(answer);
  respond(method_call, result);
}

void respond_error(FlMethodCall* method_call, const gchar* code,
                   const gchar* message) {
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond_error(method_call, code, message, nullptr,
                                    &error)) {
    g_warning("Failed to send a response: %s", error->message);
  }
}

// Starts [app] on [path], with a launch context so the new window gets the
// focus. "opened" or "failed".
const gchar* launch(GAppInfo* app, const gchar* path, GtkWindow* window) {
  g_autoptr(GFile) file = g_file_new_for_path(path);
  GList files = {file, nullptr, nullptr};
  g_autoptr(GdkAppLaunchContext) context =
      gdk_display_get_app_launch_context(gtk_widget_get_display(
          GTK_WIDGET(window)));
  g_autoptr(GError) error = nullptr;
  if (!g_app_info_launch(app, &files, G_APP_LAUNCH_CONTEXT(context), &error)) {
    g_warning("Could not open a file with %s: %s", g_app_info_get_id(app),
              error->message);
    return "failed";
  }
  return "opened";
}

// The "Open with" dialog waiting for the user.
struct Chooser {
  FlMethodCall* method_call;
  gchar* path;
};

void chooser_free(gpointer data, GClosure*) {
  Chooser* chooser = static_cast<Chooser*>(data);
  g_object_unref(chooser->method_call);
  g_free(chooser->path);
  g_free(chooser);
}

void chooser_response_cb(GtkDialog* dialog, gint response, gpointer data) {
  Chooser* chooser = static_cast<Chooser*>(data);
  const gchar* answer = "cancelled";
  if (response == GTK_RESPONSE_OK) {
    g_autoptr(GAppInfo) app =
        gtk_app_chooser_get_app_info(GTK_APP_CHOOSER(dialog));
    answer = app == nullptr
                 ? "cancelled"
                 : launch(app, chooser->path,
                          gtk_window_get_transient_for(GTK_WINDOW(dialog)));
  }
  respond_string(chooser->method_call, answer);
  // Frees `chooser` with the signal handler.
  gtk_widget_destroy(GTK_WIDGET(dialog));
}

// A copy running on a worker thread.
struct Copy {
  gchar* source;
  gchar* destination;
};

void copy_free(gpointer data) {
  Copy* copy = static_cast<Copy*>(data);
  g_free(copy->source);
  g_free(copy->destination);
  g_free(copy);
}

void copy_thread(GTask* task, gpointer, gpointer data, GCancellable*) {
  Copy* copy = static_cast<Copy*>(data);
  // Copy next to the destination first, then put it in place, so an
  // existing file (the user agreed to replace it) is only replaced by a
  // complete copy. A leftover partial file is removed first: replacing it
  // would keep its permissions.
  g_autofree gchar* partial =
      g_strconcat(copy->destination, ".ferrybeam-partial", nullptr);
  g_unlink(partial);
  g_autoptr(GFile) source = g_file_new_for_path(copy->source);
  g_autoptr(GFile) temporary = g_file_new_for_path(partial);
  g_autoptr(GError) error = nullptr;
  // TARGET_DEFAULT_PERMS: the user's default permissions (umask), not the
  // source's, so the copy never gets the executable bit.
  if (!g_file_copy(source, temporary, G_FILE_COPY_TARGET_DEFAULT_PERMS,
                   nullptr, nullptr, nullptr, &error)) {
    g_unlink(partial);
    g_task_return_error(task, g_steal_pointer(&error));
    return;
  }
  if (g_rename(partial, copy->destination) != 0) {
    int saved = errno;
    g_unlink(partial);
    g_task_return_new_error(task, G_IO_ERROR, g_io_error_from_errno(saved),
                            "rename failed: %s", g_strerror(saved));
    return;
  }
  g_task_return_boolean(task, TRUE);
}

void copy_done_cb(GObject*, GAsyncResult* result, gpointer data) {
  g_autoptr(FlMethodCall) method_call = FL_METHOD_CALL(data);
  g_autoptr(GError) error = nullptr;
  if (g_task_propagate_boolean(G_TASK(result), &error)) {
    respond(method_call, nullptr);
  } else {
    respond_error(method_call, "copy", error->message);
  }
}

}  // namespace

ReceivedFiles* received_files_new(GtkWindow* window) {
  ReceivedFiles* files = g_new0(ReceivedFiles, 1);
  files->window = window;
  return files;
}

void received_files_free(ReceivedFiles* files) {
  g_free(files->root);
  g_free(files);
}

gboolean received_files_handle_method_call(ReceivedFiles* files,
                                           FlMethodCall* method_call) {
  const gchar* method = fl_method_call_get_name(method_call);
  FlValue* args = fl_method_call_get_args(method_call);

  if (g_strcmp0(method, "setFilesRoot") == 0) {
    const gchar* root = string_arg(args, "root");
    if (root != nullptr && files->root == nullptr &&
        g_path_is_absolute(root)) {
      // The directory may not exist before the first download.
      g_mkdir_with_parents(root, 0700);
      char* real = realpath(root, nullptr);
      if (real != nullptr) {
        files->root = g_strdup(real);
        free(real);
      }
    }
    respond(method_call, nullptr);
  } else if (g_strcmp0(method, "previewFile") == 0 ||
             g_strcmp0(method, "openWith") == 0) {
    g_autofree gchar* path = file_safety::CheckedPath(
        string_arg(args, "path"), files->root, bool_arg(args, "own"));
    g_autofree gchar* type =
        path != nullptr ? file_safety::ContentType(path) : nullptr;
    if (type == nullptr) {
      respond_string(method_call, "failed");
    } else if (file_safety::IsDangerous(path, type)) {
      // Never started from here, whatever the UI decided: the UI explains
      // and offers to show the file in its folder instead.
      respond_string(method_call, "dangerous");
    } else if (g_strcmp0(method, "previewFile") == 0) {
      g_autoptr(GAppInfo) app = g_app_info_get_default_for_type(type, FALSE);
      respond_string(method_call, app == nullptr
                                      ? "noApp"
                                      : launch(app, path, files->window));
    } else {
      g_autoptr(GFile) file = g_file_new_for_path(path);
      GtkWidget* dialog = gtk_app_chooser_dialog_new(
          files->window,
          static_cast<GtkDialogFlags>(GTK_DIALOG_MODAL |
                                      GTK_DIALOG_DESTROY_WITH_PARENT),
          file);
      Chooser* chooser = g_new0(Chooser, 1);
      chooser->method_call = FL_METHOD_CALL(g_object_ref(method_call));
      chooser->path = g_steal_pointer(&path);
      g_signal_connect_data(dialog, "response",
                            G_CALLBACK(chooser_response_cb), chooser,
                            chooser_free, static_cast<GConnectFlags>(0));
      gtk_widget_show(dialog);
    }
  } else if (g_strcmp0(method, "copyOut") == 0) {
    g_autofree gchar* source = file_safety::CheckedPath(
        string_arg(args, "source"), files->root, FALSE);
    const gchar* destination = string_arg(args, "destination");
    if (source == nullptr || destination == nullptr ||
        !g_path_is_absolute(destination)) {
      respond_error(method_call, "refused", "not a received file");
    } else {
      Copy* copy = g_new0(Copy, 1);
      copy->source = g_steal_pointer(&source);
      copy->destination = g_strdup(destination);
      g_autoptr(GTask) task = g_task_new(nullptr, nullptr, copy_done_cb,
                                         g_object_ref(method_call));
      g_task_set_task_data(task, copy, copy_free);
      g_task_run_in_thread(task, copy_thread);
    }
  } else if (g_strcmp0(method, "copyImage") == 0) {
    FlValue* png = args != nullptr &&
                           fl_value_get_type(args) == FL_VALUE_TYPE_MAP
                       ? fl_value_lookup_string(args, "png")
                       : nullptr;
    gboolean copied = FALSE;
    if (png != nullptr &&
        fl_value_get_type(png) == FL_VALUE_TYPE_UINT8_LIST) {
      g_autoptr(GdkPixbufLoader) loader =
          gdk_pixbuf_loader_new_with_type("png", nullptr);
      gboolean decoded =
          loader != nullptr &&
          gdk_pixbuf_loader_write(loader, fl_value_get_uint8_list(png),
                                  fl_value_get_length(png), nullptr);
      // Closed in every case: a loader must not be freed open.
      if (loader != nullptr) {
        decoded = gdk_pixbuf_loader_close(loader, nullptr) && decoded;
      }
      if (decoded) {
        GdkPixbuf* picture = gdk_pixbuf_loader_get_pixbuf(loader);
        if (picture != nullptr) {
          gtk_clipboard_set_image(
              gtk_clipboard_get_for_display(
                  gtk_widget_get_display(GTK_WIDGET(files->window)),
                  GDK_SELECTION_CLIPBOARD),
              picture);
          copied = TRUE;
        }
      }
    }
    g_autoptr(FlValue) result = fl_value_new_bool(copied);
    respond(method_call, result);
  } else {
    return FALSE;
  }
  return TRUE;
}
