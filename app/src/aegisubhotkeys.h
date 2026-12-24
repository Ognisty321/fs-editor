// Aegisub's hotkey.json, read for the import in the hotkey window: its keys, and which command here
// does what each of its commands does.
#pragma once

#include <QByteArray>
#include <QKeySequence>
#include <QString>
#include <QStringList>

#include <vector>

namespace aegisub {

struct Hotkey {
    QString context, command, key; // as the file names them: "Default", "edit/undo", "Ctrl-Z"
};

// Every key of the file; empty when it is not a hotkey file of Aegisub's
std::vector<Hotkey> readHotkeys(const QByteArray &json);

// "Ctrl-KP_Add" as a key here, empty when there is no such key
QKeySequence keySequence(const QString &key);

// The ids of the commands here that do what Aegisub's does in that context: the first is the one
// to give a key to, the others are the same under a second key. Empty when there is none; a
// script's macro ("automation/lua/...") is not looked up here.
QStringList commandsFor(const QString &context, const QString &command);

// where Aegisub keeps the file: the file if it is there, else the folder it would be in
QString hotkeyFile();

} // namespace aegisub
