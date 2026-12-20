#include "ardia/desktop/ac_desktop_clipboard.h"

#include <string>
#include <utility>

#include "ardia/desktop/ac_desktop_engine_api.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "ui/base/clipboard/clipboard.h"
#include "ui/base/clipboard/scoped_clipboard_writer.h"
#include "ui/base/data_transfer_policy/data_transfer_endpoint.h"

namespace ardia::desktop {

namespace {

void ReadOutsideTheCaller(DesktopClipboardReply reply) {
  ui::Clipboard* clipboard = ui::Clipboard::GetForCurrentThread();
  if (!clipboard) {
    std::move(reply).Run(base::Value(ErrorDict("no clipboard")));
    return;
  }
  ui::DataTransferEndpoint reader(ui::EndpointType::kDefault,
                                  {.notify_if_restricted = false});
  clipboard->ReadText(
      ui::ClipboardBuffer::kCopyPaste, reader,
      base::BindOnce(
          [](DesktopClipboardReply done, std::u16string text) {
            base::DictValue result;
            result.Set("text", base::UTF16ToUTF8(text));
            std::move(done).Run(base::Value(std::move(result)));
          },
          std::move(reply)));
}

void WriteOutsideTheCaller(std::u16string text, DesktopClipboardReply reply) {
  if (!ui::Clipboard::GetForCurrentThread()) {
    std::move(reply).Run(base::Value(ErrorDict("no clipboard")));
    return;
  }
  {
    ui::ScopedClipboardWriter writer(ui::ClipboardBuffer::kCopyPaste);
    writer.WriteText(std::move(text));
  }
  std::move(reply).Run(base::Value(OkDict()));
}

}

void ReadDesktopClipboardText(DesktopClipboardReply reply) {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&ReadOutsideTheCaller, std::move(reply)));
}

void WriteDesktopClipboardText(const base::DictValue& args,
                               DesktopClipboardReply reply) {
  const std::string* text = args.FindString("text");
  if (!text) {
    std::move(reply).Run(base::Value(ErrorDict("no text")));
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&WriteOutsideTheCaller,
                                base::UTF8ToUTF16(*text), std::move(reply)));
}

}
