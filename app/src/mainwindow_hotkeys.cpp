// MainWindow's keys: a command's keys, everywhere or in one panel, looked up, shown and changed;
// the hotkey window; and the event filter that gives a panel its keys before the window's
// shortcuts take them.
#include "mainwindow_p.h"

#include "aegisubhotkeys.h"
#include "audiobox.h"
#include "editbox.h"
#include "grid.h"
#include "icons.h"
#include "tabpanel.h"
#include "videobox.h"
#include "visualtools.h"

#include <QAbstractSpinBox>
#include <QApplication>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QDropEvent>
#include <QFile>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QKeyEvent>
#include <QKeySequenceEdit>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QMessageBox>
#include <QMimeData>
#include <QMouseEvent>
#include <QPointer>
#include <QPushButton>
#include <QSettings>
#include <QStyle>
#include <QTabBar>
#include <QTimer>
#include <QToolBar>
#include <QToolButton>
#include <QToolTip>
#include <QTreeWidget>
#include <QVBoxLayout>

#include <algorithm>
#include <functional>
#include <iterator>
#include <utility>
#include <vector>

#ifdef Q_OS_WIN
#define NOMINMAX
#include <windows.h>
#endif

// the command's own name: a menu text may say more (Undo's step); a macro's is kept apart
QString commandName(const QAction *a) {
    const QVariant name = a->property("name");
    return name.isValid() ? name.toString() : fs::plainText(a->text());
}

namespace {
// By KeyContext. The settings name a context as Aegisub's hotkey.json does.
struct ContextName {
    const char *id, *title;
};
constexpr ContextName kContexts[] = {
    {"Default", QT_TRANSLATE_NOOP("MainWindow", "Everywhere")},
    {"Video", QT_TRANSLATE_NOOP("MainWindow", "Video")},
    {"Audio", QT_TRANSLATE_NOOP("MainWindow", "Audio")},
    {"Subtitle Grid", QT_TRANSLATE_NOOP("MainWindow", "Grid")},
    {"Subtitle Edit Box", QT_TRANSLATE_NOOP("MainWindow", "Edit box")},
    {"Styling Assistant", QT_TRANSLATE_NOOP("MainWindow", "Styling assistant")},
    {"Translation Assistant", QT_TRANSLATE_NOOP("MainWindow", "Translation assistant")},
};

QString contextTitle(KeyContext c) { return QCoreApplication::translate("MainWindow", kContexts[int(c)].title); }

// where the command's default key works; a panel's own command has its panel
KeyContext homeContext(const QAction *a) { return KeyContext(a->property("context").toInt()); }

QList<KeyBinding> defaultBindings(const QAction *a) {
    const auto k = a->property("defaultKey").value<QKeySequence>();
    return k.isEmpty() ? QList<KeyBinding>{} : QList{KeyBinding{homeContext(a), k}};
}

// A saved key: "Ctrl+K", or "Audio:Ctrl+K" where it works in another place than the command's
// default key does. Keys saved before there were contexts name none and stay what they were.
KeyBinding parseBinding(const QString &s, KeyContext home) {
    for (int c = 0; c < int(std::size(kContexts)); ++c)
        if (const QString id = QString(kContexts[c].id) + ':'; s.startsWith(id))
            return {KeyContext(c), QKeySequence(s.mid(id.size()))};
    return {home, QKeySequence(s)};
}

QString savedBinding(const KeyBinding &b, KeyContext home) {
    return (b.context == home ? QString() : QString(kContexts[int(b.context)].id) + ':') + b.key.toString();
}

QString bindingText(const KeyBinding &b) {
    const QString key = b.key.toString(QKeySequence::NativeText);
    return b.context == KeyContext::Everywhere ? key : contextTitle(b.context) + ": " + key;
}

// the panel the widget is or is part of, in the main window or in one of its own (the detached video)
KeyContext contextOf(const QWidget *w) {
    for (; w; w = w->isWindow() ? nullptr : w->parentWidget()) {
        if (qobject_cast<const VideoBox *>(w)) return KeyContext::Video;
        if (qobject_cast<const AudioBox *>(w)) return KeyContext::Audio;
        if (qobject_cast<const Grid *>(w)) return KeyContext::Grid;
        if (qobject_cast<const EditBox *>(w)) return KeyContext::EditBox;
    }
    return KeyContext::Everywhere;
}

// The key without what Shift makes of it, 0 if that is not known: Qt has Shift+1 as "!", Aegisub as "1"
int unshifted(const QKeyEvent *e) {
    if (!(e->modifiers() & Qt::ShiftModifier)) return 0;
#ifdef Q_OS_WIN
    const UINT vk = e->nativeVirtualKey();
    if (vk >= '0' && vk <= '9') return int(vk);
    const UINT ch = MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) & 0x7fff;
    return ch > ' ' && ch < 0x7f ? int(ch) : 0;
#else
    // the row of digits, by its place on the keyboard
    const quint32 at = e->nativeScanCode();
    return at >= 10 && at <= 19 ? '0' + int(at - 9) % 10 : 0;
#endif
}

// do nothing without translation mode, which leaves their keys (Ctrl+D, Alt+Down) to the window
bool isTranslationModes(const QAction *a) {
    const QString id = a->objectName();
    return id == "editNextDoubtful" || id == "editNextUntranslated" || id == "editSetDoubtful";
}

bool isFunctionKey(const QKeyEvent *e) { return e->key() >= Qt::Key_F1 && e->key() <= Qt::Key_F35; }

// whether the key types or moves the cursor in that widget, a text field
bool typesInto(const QWidget *w, const QKeyEvent *e) {
    const auto *box = qobject_cast<const QComboBox *>(w);
    if (!w->testAttribute(Qt::WA_InputMethodEnabled) && !(box && box->isEditable()) && !qobject_cast<const QAbstractSpinBox *>(w))
        return false;
    const auto mods = e->modifiers() & (Qt::ControlModifier | Qt::AltModifier);
    if (!mods) return !isFunctionKey(e);
    // AltGr comes as Ctrl and Alt: with a text it types a letter
    return mods == (Qt::ControlModifier | Qt::AltModifier) && !e->text().isEmpty() && e->text().at(0).isPrint();
}
} // namespace

QList<KeyBinding> MainWindow::bindings(const QAction *a) const {
    QList<KeyBinding> l;
    for (const auto &k : a->shortcuts()) l.append({KeyContext::Everywhere, k});
    for (const auto &b : m_panelKeys)
        if (b.action == a) l.append(b);
    return l;
}

void MainWindow::setBindings(QAction *a, const QList<KeyBinding> &keys) {
    std::erase_if(m_panelKeys, [a](const PanelBinding &b) { return !b.action || b.action == a; });
    QList<QKeySequence> everywhere;
    for (const auto &b : keys)
        if (b.key.isEmpty()) continue;
        else if (b.context == KeyContext::Everywhere) everywhere << b.key;
        else m_panelKeys.push_back({b, a});
    a->setShortcuts(everywhere);
    showHotkey(a);
}

void MainWindow::loadBindings(QAction *a) {
    // any number of keys per command, as Aegisub binds them; "" when all were taken off
    const QVariant saved = QSettings().value("hotkeys/" + a->objectName());
    if (!saved.isValid()) return setBindings(a, defaultBindings(a));
    QList<KeyBinding> keys;
    for (const QString &k : saved.toStringList()) keys << parseBinding(k, homeContext(a));
    setBindings(a, keys);
}

QString MainWindow::keysText(const QAction *a) const {
    QStringList l;
    for (const auto &b : bindings(a)) l << bindingText(b);
    return l.join(", ");
}

QString MainWindow::keysIn(const QString &id, KeyContext context) const {
    const QAction *a = action(id);
    if (!a) return {};
    QStringList own, everywhere;
    for (const auto &b : bindings(a))
        if (b.context == context || b.context == KeyContext::Everywhere)
            (b.context == context ? own : everywhere) << b.key.toString(QKeySequence::NativeText);
    return (own + everywhere).join(", ");
}

void MainWindow::showHotkey(QAction *a) const {
    const QString key = keysText(a);
    a->setToolTip(key.isEmpty() ? commandName(a) : QString("%1 (%2)").arg(commandName(a), key));
}

QAction *MainWindow::hotkey(const QKeyEvent *e, KeyContext context) const {
    // composed text (a dead key, Alt+numpad) has no key: its empty sequence would match every unbound command
    if (e->key() == 0 || e->key() == Qt::Key_unknown) return nullptr;
    const auto idle = [this](const QAction *a) {
        return isTranslationModes(a) && !(current() && current()->s().file_info().tl_mode);
    };
    const auto pressed = Qt::Key(e->key()), key = pressed == Qt::Key_Enter ? Qt::Key_Return : pressed;
    QList<QKeySequence> tries; // most keys are one
    for (const auto mods : {e->modifiers(), e->modifiers() & ~Qt::KeypadModifier})
        for (const auto k : {pressed, key})
            if (const QKeySequence s(QKeyCombination(mods, k)); !tries.contains(s)) tries << s;
    if (const int plain = unshifted(e); plain && plain != e->key())
        tries << QKeySequence(QKeyCombination(e->modifiers() & ~Qt::KeypadModifier, Qt::Key(plain)));
    // a sign typed with Shift is bound as the sign alone, as the hotkey dialog's field reads it
    if (const auto mods = e->modifiers(); (mods & Qt::ShiftModifier) && !(mods & Qt::KeypadModifier) &&
                                          pressed > Qt::Key_Space && pressed < Qt::Key_Escape && !QChar(ushort(pressed)).isLetterOrNumber())
        tries << QKeySequence(QKeyCombination(mods & ~Qt::ShiftModifier, pressed));
    for (const auto &s : std::as_const(tries)) {
        // hidden: a macro of another file's script
        if (context == KeyContext::Everywhere) {
            for (auto *a : m_actions)
                if (a->isVisible() && a->shortcuts().contains(s)) return a;
        } else {
            for (const auto &b : m_panelKeys)
                if (b.context == context && b.key == s && b.action && b.action->isVisible() && !idle(b.action))
                    return b.action;
        }
    }
    return nullptr;
}

bool MainWindow::runHotkey(const QKeyEvent *e, KeyContext context, const std::function<void(const QString &)> &own) const {
    QAction *a = hotkey(e, context);
    if (!a) return false;
    if (own && homeContext(a) == context) own(a->objectName());
    else a->trigger();
    return true;
}

void MainWindow::assignHotkey(QAction *action) {
    const QPointer<QAction> a(action); // a script read again meanwhile takes its macros' actions away
    const KeyContext home = homeContext(a);
    QDialog d(this);
    d.setWindowTitle(tr("Hotkey for \"%1\"").arg(commandName(a)));
    auto *v = new QVBoxLayout(&d);
    v->addWidget(new QLabel(tr("Each of these keys runs the command:"), &d));
    auto *rowsLayout = new QVBoxLayout;
    v->addLayout(rowsLayout);
    struct Row {
        QKeySequenceEdit *key;
        QComboBox *where;
        KeyBinding binding() const { return {KeyContext(where->currentIndex()), key->keySequence()}; }
    };
    std::vector<Row> rows;
    // what the same keys run in the other places: allowed, the panel's comes first while it has
    // the keyboard
    auto *others = new QLabel(&d);
    others->setTextFormat(Qt::PlainText);
    others->setWordWrap(true);
    const auto showOthers = [&, others] {
        QStringList l;
        for (const auto &row : rows)
            for (const auto *other : std::as_const(m_actions)) {
                if (other == a || row.key->keySequence().isEmpty()) continue;
                for (const auto &b : bindings(other))
                    if (b.key == row.binding().key && b.context != row.binding().context)
                        l << tr("%1: %2 runs \"%3\"")
                                 .arg(contextTitle(b.context), b.key.toString(QKeySequence::NativeText), commandName(other));
            }
        l.removeDuplicates();
        others->setText(l.isEmpty() ? QString() : tr("The same key in other places:") + '\n' + l.join('\n'));
        others->setVisible(!l.isEmpty());
    };
    const std::function<void(const KeyBinding &)> addRow = [&](const KeyBinding &b) {
        auto *line = new QHBoxLayout;
        auto *e = new QKeySequenceEdit(b.key, &d);
        e->setMaximumSequenceLength(1);
        e->setClearButtonEnabled(true);
        auto *where = new QComboBox(&d);
        where->setToolTip(tr("Where the key works: everywhere, or only while that panel has the keyboard"));
        for (int c = 0; c < int(std::size(kContexts)); ++c) where->addItem(contextTitle(KeyContext(c)));
        where->setCurrentIndex(int(b.context));
        line->addWidget(e, 1);
        line->addWidget(where);
        rowsLayout->addLayout(line);
        rows.push_back({e, where});
        // a free row stays last, for one more key
        connect(e, &QKeySequenceEdit::keySequenceChanged, &d, [&, e](const QKeySequence &s) {
            if (!s.isEmpty() && e == rows.back().key) addRow({home, {}});
            showOthers();
        });
        connect(where, &QComboBox::currentIndexChanged, &d, showOthers);
    };
    for (const auto &b : bindings(a)) addRow(b);
    addRow({home, {}});
    v->addWidget(others);
    showOthers();
    auto *bb = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel | QDialogButtonBox::Reset, &d);
    bb->button(QDialogButtonBox::Reset)->setText(tr("Clear"));
    connect(bb->button(QDialogButtonBox::Reset), &QPushButton::clicked, &d, [&] {
        for (const auto &row : rows) row.key->clear();
    });
    connect(bb, &QDialogButtonBox::accepted, &d, &QDialog::accept);
    connect(bb, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    v->addWidget(bb);
    rows.front().key->setFocus(); // a typed key replaces the first, as with one key per command
    const bool accepted = d.exec() == QDialog::Accepted;
    // the dialog's end takes the edits' focus, which signals into the locals gone by then
    for (const auto &row : rows) {
        disconnect(row.key, nullptr, &d, nullptr);
        disconnect(row.where, nullptr, &d, nullptr);
    }
    if (!accepted || !a) return;
    QList<KeyBinding> keys;
    for (const auto &row : rows)
        if (const auto b = row.binding(); !b.key.isEmpty() && !keys.contains(b)) keys << b;
    setHotkey(a, keys);
}

// Takes each key over from another command after asking (that one keeps its other keys); default
// keys are not stored, so a new default applies. A key clashes only within one context: the same
// key of a panel and of the whole window go one before the other, as Aegisub looks them up.
bool MainWindow::setHotkey(QPointer<QAction> a, const QList<KeyBinding> &keys) {
    std::vector<std::pair<QPointer<QAction>, KeyBinding>> taken;
    for (auto *other : std::as_const(m_actions))
        for (const auto &b : bindings(other))
            if (other != a && keys.contains(b)) taken.push_back({other, b});
    // all asked before the first is taken: a No leaves every key where it was
    for (const auto &[other, b] : taken)
        if (other && !confirm(tr("%1 is used by \"%2\". Take it over?").arg(bindingText(b), commandName(other)))) return false;
    if (!a) return false; // its script was read again under the question
    for (const auto &[other, b] : taken) {
        if (!other) continue;
        auto left = bindings(other);
        left.removeAll(b);
        storeBindings(other, left);
    }
    storeBindings(a, keys);
    return true;
}

void MainWindow::storeBindings(QAction *a, const QList<KeyBinding> &keys) {
    setBindings(a, keys);
    QSettings st;
    const QString at = "hotkeys/" + a->objectName();
    QStringList l;
    for (const auto &b : keys) l << savedBinding(b, homeContext(a));
    if (keys == defaultBindings(a)) st.remove(at);
    else if (l.isEmpty()) st.setValue(at, QString()); // an empty list reads back as unset
    else st.setValue(at, l);
}

// Each key of Aegisub's file comes to do here what it does there, and takes the place of what it did
// here; the other keys stay. What would change is shown first. Its context "Always" is the audio's
// keys in Medusa mode, which here are the audio's own.
void MainWindow::importAegisubHotkeys(const QString &path, QWidget *parent) {
    ensureAutoload(); // the macros take their keys too
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly))
        return void(QMessageBox::warning(parent, tr("Import from Aegisub"), tr("\"%1\" could not be read: %2").arg(path, f.errorString())));
    struct Item {
        KeyBinding binding;
        int order;
        QString command, key;
    };
    std::vector<Item> items;
    bool known = false; // a context of Aegisub's: it is its file
    for (const auto &h : aegisub::readHotkeys(f.readAll())) {
        const bool always = h.context == "Always";
        const auto *c = std::ranges::find_if(kContexts, [&](const ContextName &n) { return h.context == n.id; });
        if (!always && c == std::end(kContexts)) continue;
        known = true;
        const auto context = always ? KeyContext::Audio : KeyContext(c - kContexts);
        const QKeySequence key = aegisub::keySequence(h.key);
        // The keys everywhere first, which decide what is left to do for a panel; "Always" before
        // the audio's own, which go before it unless Medusa mode is on; a key of the keypad after
        // the same one of the keyboard, whose command it runs without one of its own.
        const bool keypad = !key.isEmpty() && (key[0].keyboardModifiers() & Qt::KeypadModifier);
        items.push_back({{context, key}, (always ? 2 : context == KeyContext::Everywhere ? 0 : 4) + keypad, h.command, h.key});
    }
    if (!known)
        return void(QMessageBox::warning(parent, tr("Import from Aegisub"),
                                         tr("\"%1\" is not a hotkey file of Aegisub (hotkey.json).").arg(path)));
    std::ranges::stable_sort(items, {}, &Item::order);

    std::vector<std::pair<QAction *, QList<KeyBinding>>> plan;
    QHash<QString, QAction *> macros; // by Aegisub's name
    for (auto *a : std::as_const(m_actions)) {
        if (a->menu()) continue;
        plan.push_back({a, bindings(a)});
        if (const QString name = a->property("aegisubCommand").toString(); !name.isEmpty()) macros.insert(name, a);
    }
    const auto old = plan;
    using Plan = decltype(plan);
    const auto owner = [](const Plan &in, const KeyBinding &b) -> QAction * {
        for (const auto &[a, keys] : in)
            if (keys.contains(b)) return a;
        return nullptr;
    };
    // what the key runs there, as hotkey() finds it; a text field types the keys it has no command for
    const auto runs = [&owner](const Plan &in, const KeyBinding &b) -> QAction * {
        const auto mods = b.key[0].keyboardModifiers();
        const auto k = b.key[0].key(), main = k == Qt::Key_Enter ? Qt::Key_Return : k;
        const bool window = b.context == KeyContext::Video || b.context == KeyContext::Audio || b.context == KeyContext::Grid;
        for (const auto context : {b.context, KeyContext::Everywhere})
            if (context == b.context || window)
                for (const auto m : {mods, mods & ~Qt::KeypadModifier})
                    for (const auto key : {k, main})
                        if (auto *a = owner(in, {context, QKeySequence(QKeyCombination(m, key))})) return a;
        return nullptr;
    };
    const auto release = [&plan](const KeyBinding &b) {
        for (auto &[a, keys] : plan) keys.removeAll(b);
    };

    struct Change {
        KeyBinding binding;
        QAction *now, *before;
    };
    std::vector<Change> changes;
    const auto change = [&changes](const KeyBinding &b, QAction *now, QAction *before) {
        for (auto &c : changes)
            if (c.binding == b) return void(c.now = now);
        changes.push_back({b, now, before});
    };
    QList<QStringList> missing;
    for (const auto &item : items) {
        const KeyBinding &b = item.binding;
        const auto leave = [&](const QString &why) {
            missing << QStringList{b.key.isEmpty() ? item.key : bindingText(b), item.command, why};
        };
        QList<QAction *> targets;
        const bool macro = item.command.startsWith("automation/");
        if (macro) {
            if (auto *a = macros.value(item.command)) targets << a;
        } else {
            for (const QString &id : aegisub::commandsFor(kContexts[int(b.context)].id, item.command))
                if (auto *a = action(id)) targets << a;
        }
        if (targets.isEmpty()) {
            leave(macro ? tr("the script is not loaded") : tr("no such command here"));
            continue;
        }
        if (b.key.isEmpty()) {
            leave(tr("no such key here"));
            continue;
        }
        if (!targets.contains(runs(plan, b))) {
            release(b);
            std::ranges::find(plan, targets[0], &Plan::value_type::first)->second << b;
            change(b, targets[0], runs(old, b));
        }
        // A key of Aegisub's "Default" works in each panel the file gives no key of its own for it,
        // so ours for that panel makes way.
        if (b.context != KeyContext::Everywhere) continue;
        for (int c = 1; c < int(std::size(kContexts)); ++c) {
            const KeyBinding panel{KeyContext(c), b.key};
            if (std::ranges::any_of(items, [&](const Item &i) { return i.binding == panel; })) continue;
            if (auto *a = owner(plan, panel); a && !targets.contains(a) && !isTranslationModes(a)) {
                release(panel);
                change(panel, targets[0], a);
            }
        }
    }
    std::erase_if(changes, [](const Change &c) { return c.now == c.before; });

    QDialog d(parent);
    d.setWindowTitle(tr("Import from Aegisub"));
    d.resize(680, 560);
    auto *v = new QVBoxLayout(&d);
    const auto table = [&](const QString &title, const QStringList &header) {
        auto *label = new QLabel(title, &d);
        label->setWordWrap(true);
        v->addWidget(label);
        auto *t = new QTreeWidget(&d);
        t->setHeaderLabels(header);
        t->setRootIsDecorated(false);
        t->setUniformRowHeights(true);
        v->addWidget(t);
        label->setBuddy(t);
        return t;
    };
    if (changes.empty()) {
        v->addWidget(new QLabel(tr("The keys here already do what they do in that file."), &d));
    } else {
        auto *t = table(tr("These keys will do what they do in Aegisub. The other keys stay as they are."),
                        {tr("Hotkey"), tr("Command"), tr("Instead of")});
        for (const auto &c : changes)
            new QTreeWidgetItem(t, {bindingText(c.binding), commandName(c.now), c.before ? commandName(c.before) : QString()});
        for (int k : {0, 1}) t->resizeColumnToContents(k);
        v->setStretchFactor(t, 3);
    }
    if (!missing.isEmpty()) {
        auto *t = table(tr("These keys cannot be taken over:"), {tr("Hotkey"), tr("Command in Aegisub"), tr("Reason")});
        for (const auto &m : std::as_const(missing)) new QTreeWidgetItem(t, m);
        for (int k : {0, 1}) t->resizeColumnToContents(k);
        v->setStretchFactor(t, 1);
    }
    if (changes.empty() && missing.isEmpty()) d.resize(d.sizeHint());
    auto *bb = new QDialogButtonBox(&d);
    if (!changes.empty()) bb->addButton(tr("Import"), QDialogButtonBox::AcceptRole);
    bb->addButton(changes.empty() ? QDialogButtonBox::Close : QDialogButtonBox::Cancel);
    connect(bb, &QDialogButtonBox::accepted, &d, &QDialog::accept);
    connect(bb, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    v->addWidget(bb);
    // a script read again under the question makes its macros' actions anew
    std::vector<QPointer<QAction>> alive;
    for (const auto &[a, keys] : plan) alive.push_back(a);
    if (d.exec() != QDialog::Accepted) return;
    for (size_t k = 0; k < plan.size(); ++k)
        if (alive[k] && bindings(alive[k]) != plan[k].second) storeBindings(alive[k], plan[k].second);
}

// Aegisub's and Kainote's hotkey list: every command, also those only reachable by a key (tabs);
// a hotkey that differs from the default is bold.
void MainWindow::editHotkeys() {
    // the macros of the autoload scripts are listed too; loading them later would also build
    // the automation menu anew under the list
    ensureAutoload();
    QDialog d(this);
    d.setWindowTitle(tr("Hotkeys"));
    d.resize(680, 600);
    auto *v = new QVBoxLayout(&d);
    auto *filter = new QLineEdit(&d);
    filter->setPlaceholderText(tr("Search"));
    filter->setClearButtonEnabled(true);
    v->addWidget(filter);
    auto *list = new QTreeWidget(&d);
    list->setHeaderLabels({tr("Command"), tr("Menu"), tr("Hotkey")});
    list->setRootIsDecorated(false);
    list->setUniformRowHeights(true);
    v->addWidget(list, 1);
    const int side = style()->pixelMetric(QStyle::PM_SmallIconSize);
    QPixmap blank(side, side); // keeps names without an icon in line
    blank.fill(Qt::transparent);
    for (QAction *a : std::as_const(m_actions)) {
        if (a->menu()) continue; // a submenu (recent files) has nothing to run
        QString menu;
        for (QObject *o : a->associatedObjects())
            if (auto *m = qobject_cast<QMenu *>(o)) {
                menu = fs::plainText(m->title());
                break;
            }
        auto *it = new QTreeWidgetItem(list, {commandName(a), menu});
        it->setIcon(0, a->icon().isNull() ? QIcon(blank) : a->icon());
        // watched: a script read again while the list is open takes its macros' actions away
        it->setData(0, Qt::UserRole, QVariant::fromValue(QPointer<QAction>(a)));
    }
    list->sortItems(1, Qt::AscendingOrder);
    // the keys stay in sight next to a long macro name
    list->header()->setStretchLastSection(false);
    list->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    const auto refresh = [list, this] {
        // the columns are fitted once at the end: fitted to the contents they were measured again,
        // every line of them, for each line changed (a second for each key set)
        for (int c : {1, 2}) list->header()->setSectionResizeMode(c, QHeaderView::Fixed);
        for (int i = 0; i < list->topLevelItemCount(); ++i) {
            auto *it = list->topLevelItem(i);
            const auto a = it->data(0, Qt::UserRole).value<QPointer<QAction>>();
            it->setDisabled(!a);
            if (!a) continue;
            it->setText(2, keysText(a));
            QFont f = it->font(0);
            f.setBold(bindings(a) != defaultBindings(a));
            it->setFont(2, f);
        }
        for (int c : {1, 2}) list->header()->setSectionResizeMode(c, QHeaderView::ResizeToContents);
    };
    refresh();
    connect(filter, &QLineEdit::textChanged, &d, [list](const QString &s) {
        for (int i = 0; i < list->topLevelItemCount(); ++i) {
            auto *it = list->topLevelItem(i);
            it->setHidden(!s.isEmpty() && !it->text(0).contains(s, Qt::CaseInsensitive) &&
                          !it->text(2).contains(s, Qt::CaseInsensitive));
        }
    });
    const auto current = [list]() -> QAction * {
        auto *it = list->currentItem();
        return it ? it->data(0, Qt::UserRole).value<QPointer<QAction>>().data() : nullptr;
    };
    const auto change = [=, this] {
        if (auto *a = current()) assignHotkey(a);
        refresh();
    };
    connect(list, &QTreeWidget::itemActivated, &d, change);
    auto *bb = new QDialogButtonBox(QDialogButtonBox::Close, &d);
    connect(bb->addButton(tr("Change..."), QDialogButtonBox::ActionRole), &QPushButton::clicked, &d, change);
    connect(bb->addButton(tr("Default"), QDialogButtonBox::ActionRole), &QPushButton::clicked, &d, [=, this] {
        if (auto *a = current()) setHotkey(a, defaultBindings(a));
        refresh();
    });
    connect(bb->addButton(tr("All defaults"), QDialogButtonBox::ResetRole), &QPushButton::clicked, &d, [=, this] {
        if (!confirm(tr("Restore all hotkeys to their defaults?"))) return;
        QSettings().remove("hotkeys");
        for (auto *a : std::as_const(m_actions)) setBindings(a, defaultBindings(a));
        refresh();
    });
    connect(bb->addButton(tr("Import from Aegisub..."), QDialogButtonBox::ActionRole), &QPushButton::clicked, &d, [&d, refresh, this] {
        const QString f = QFileDialog::getOpenFileName(&d, tr("Import from Aegisub"), aegisub::hotkeyFile(),
                                                       tr("Aegisub's hotkeys (*.json);;All files (*)"));
        if (f.isEmpty()) return;
        importAegisubHotkeys(f, &d);
        refresh();
    });
    connect(bb, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    v->addWidget(bb);
    // Enter in the search or on a command is not for the first button, "All defaults"
    for (auto *b : bb->findChildren<QPushButton *>()) b->setAutoDefault(false);
    connect(filter, &QLineEdit::returnPressed, &d, [list] {
        for (int i = 0; i < list->topLevelItemCount(); ++i)
            if (auto *it = list->topLevelItem(i); !it->isHidden() && !it->isDisabled()) {
                list->setCurrentItem(it);
                return list->setFocus();
            }
    });
    d.exec();
}

// Shift+click on a menu item assigns its hotkey; also routes keys to the
// panels that use plain keys (video, audio, grid, edit box) before the
// global shortcuts take them, like Kainote's per-context hotkeys.
bool MainWindow::eventFilter(QObject *o, QEvent *e) {
    // files dropped anywhere in the window are opened; text fields would paste the path otherwise
    if (e->type() == QEvent::DragEnter || e->type() == QEvent::DragMove || e->type() == QEvent::Drop) {
        auto *de = static_cast<QDropEvent *>(e);
        auto *w = qobject_cast<QWidget *>(o);
        if (w && w != this && w->window() == this && de->mimeData()->hasUrls() &&
            de->mimeData()->urls().value(0).isLocalFile()) {
            if (e->type() == QEvent::Drop) dropEvent(de);
            else de->acceptProposedAction();
            return true;
        }
    }
    // a toolbar button dragged onto another takes its place (Kainote); menu buttons open on press
    if ((e->type() == QEvent::MouseMove || e->type() == QEvent::MouseButtonRelease) && m_toolbar &&
        o->parent() == m_toolbar)
        if (auto *src = qobject_cast<QToolButton *>(o); src && src->defaultAction()) {
            auto *me = static_cast<QMouseEvent *>(e);
            auto *dst = qobject_cast<QToolButton *>(QApplication::widgetAt(me->globalPosition().toPoint()));
            const bool onOther = dst && dst != src && dst->parent() == m_toolbar && dst->defaultAction();
            // the button whose place the drop takes is shown pressed
            static QPointer<QToolButton> target;
            auto mark = [](QToolButton *b) {
                if (target == b) return;
                if (target) target->setDown(false);
                if ((target = b)) b->setDown(true);
            };
            if (e->type() == QEvent::MouseMove && (me->buttons() & Qt::LeftButton)) {
                src->setCursor(onOther ? Qt::DragMoveCursor : Qt::ArrowCursor);
                mark(onOther ? dst : nullptr);
            } else if (e->type() == QEvent::MouseButtonRelease && me->button() == Qt::LeftButton) {
                src->unsetCursor();
                mark(nullptr);
                QStringList l = QSettings().value("toolbar/ids", kToolbarDefault).toStringList();
                const int from = l.indexOf(m_actions.key(src->defaultAction()));
                const int to = onOther ? l.indexOf(m_actions.key(dst->defaultAction())) : -1;
                if (from >= 0 && to >= 0) {
                    l.move(from, to);
                    QSettings().setValue("toolbar/ids", l);
                    QTimer::singleShot(0, this, [this] { buildToolbar(); });
                }
            }
        }
    // Kainote: Shift+click on a button assigns the key of its command; its tooltip names the key
    // (a toolbar button's is its command's own, which has the keys)
    if (e->type() == QEvent::MouseButtonPress || e->type() == QEvent::MouseButtonDblClick || e->type() == QEvent::ToolTip)
        if (auto *b = qobject_cast<QAbstractButton *>(o); b && b->window() == this) {
            QString id = b->property("command").toString();
            if (auto *tb = qobject_cast<QToolButton *>(b); id.isEmpty() && tb && tb->defaultAction())
                id = tb->defaultAction()->objectName();
            if (QAction *a = id.isEmpty() ? nullptr : action(id)) {
                if (e->type() == QEvent::ToolTip) {
                    const QString key = keysIn(id, homeContext(a)).section(", ", 0, 0);
                    if (key.isEmpty() || b->toolTip().isEmpty() || b->toolTip() == a->toolTip()) return false;
                    QToolTip::showText(static_cast<QHelpEvent *>(e)->globalPos(), b->toolTip() + " (" + key + ")", b);
                    return true;
                }
                auto *me = static_cast<QMouseEvent *>(e);
                if (me->button() == Qt::LeftButton && (me->modifiers() & Qt::ShiftModifier)) {
                    QTimer::singleShot(0, this, [this, id] {
                        if (QAction *later = action(id)) assignHotkey(later);
                    });
                    return true;
                }
            }
        }
    // a click in the split view's right half makes that tab active (the sides swap)
    if (e->type() == QEvent::MouseButtonPress && m_second)
        if (auto *w = qobject_cast<QWidget *>(o); w && m_second->isAncestorOf(w))
            QTimer::singleShot(0, this, [this] {
                if (m_second) m_tabs->setCurrentIndex(indexOfPanel(m_second));
            });
    if (e->type() == QEvent::MouseButtonRelease) {
        auto *me = static_cast<QMouseEvent *>(e);
        if (auto *menu = qobject_cast<QMenu *>(o); menu && (me->modifiers() & Qt::ShiftModifier)) {
            if (auto *a = menu->actionAt(me->position().toPoint()); a && !a->menu() && !a->objectName().isEmpty()) {
                menu->close();
                QTimer::singleShot(0, this, [this, a = QPointer<QAction>(a)] {
                    if (a) assignHotkey(a);
                });
                return true;
            }
        }
        if (o == m_tabs->tabBar() && me->button() == Qt::MiddleButton) {
            const int i = m_tabs->tabBar()->tabAt(me->position().toPoint());
            if (i >= 0) QTimer::singleShot(0, this, [this, i] { closeTab(i); });
            return true;
        }
    }
    if (e->type() == QEvent::ShortcutOverride || e->type() == QEvent::KeyPress) {
        auto *ke = static_cast<QKeyEvent *>(e);
        auto *w = qobject_cast<QWidget *>(o);
        const bool media = dynamic_cast<VideoView *>(o) || dynamic_cast<AudioView *>(o);
        // Medusa mode (Aegisub's "Always"): the audio's keys that type nothing (the keypad's, with Ctrl
        // or Alt, F keys) time the line from anywhere outside the video and audio, before any other key
        if (m_medusa && w && w->window() == this && !media && current() && current()->audio()->hasAudio() &&
            ((ke->modifiers() & (Qt::KeypadModifier | Qt::ControlModifier | Qt::AltModifier)) || isFunctionKey(ke)) &&
            hotkey(ke, KeyContext::Audio)) {
            if (e->type() == QEvent::KeyPress) runHotkey(ke, KeyContext::Audio);
            e->accept();
            return true;
        }
        // A panel's other controls (the video's slider, the edit box's fields) have its context too: a
        // command bound there runs, unless the key is typed. The panel's own keys, which play or edit
        // the text, stay with its view or text. Those look their keys up themselves.
        if (w && !media && !dynamic_cast<Grid *>(o) && !dynamic_cast<SubsTextEdit *>(o))
            if (const auto c = contextOf(w); c != KeyContext::Everywhere && !typesInto(w, ke))
                if (QAction *a = hotkey(ke, c); a && homeContext(a) != c) {
                    if (e->type() == QEvent::KeyPress) a->trigger();
                    e->accept();
                    return true;
                }
    }
    if (e->type() == QEvent::ShortcutOverride) {
        auto *ke = static_cast<QKeyEvent *>(e);
        const auto mods = ke->modifiers() & ~Qt::KeypadModifier;
        const int k = ke->key();
        bool wanted = false;
        if (auto *vv = dynamic_cast<VideoView *>(o); vv || dynamic_cast<AudioView *>(o)) {
            // the keys bound in the panel, even with Ctrl or Alt, and every plain key: the panel runs
            // the window's command for one it has no use for
            wanted = (!(mods & Qt::ControlModifier) && !(mods & Qt::AltModifier) && k < Qt::Key_F1) ||
                     hotkey(ke, vv ? KeyContext::Video : KeyContext::Audio);
            // Ctrl+A picks every point of a vector clip or drawing
            if (const int t = current()->video()->tools()->tool(); vv && (t == VisualTools::VClip || t == VisualTools::Draw))
                wanted = wanted || ke->matches(QKeySequence::SelectAll);
        } else if (dynamic_cast<Grid *>(o)) {
            // Alt+arrows are left to the window's commands (Aegisub's grid/move/up|down); the audio's
            // keys come after the window's, as in Aegisub's grid
            wanted = hotkey(ke, KeyContext::Grid) ||
                     (!(mods & (Qt::ControlModifier | Qt::AltModifier)) &&
                      (k == Qt::Key_Up || k == Qt::Key_Down || k == Qt::Key_PageUp || k == Qt::Key_PageDown ||
                       k == Qt::Key_Home || k == Qt::Key_End || k == Qt::Key_Return || k == Qt::Key_Enter)) ||
                     ke->matches(QKeySequence::SelectAll) || ke->matches(QKeySequence::Copy) ||
                     ke->matches(QKeySequence::Cut) || ke->matches(QKeySequence::Paste) ||
                     (current()->audio()->hasAudio() && !hotkey(ke, KeyContext::Everywhere) && hotkey(ke, KeyContext::Audio));
        } else if (auto *text = dynamic_cast<SubsTextEdit *>(o); text && text->window() == this) {
            wanted = hotkey(ke, KeyContext::EditBox);
            // the text box claims these keys for an undo of its own: they are the window's
            if (!wanted && (ke->matches(QKeySequence::Undo) || ke->matches(QKeySequence::Redo))) {
                e->ignore();
                return true;
            }
        }
        if (wanted) {
            e->accept();
            return true;
        }
    }
    return QMainWindow::eventFilter(o, e);
}
