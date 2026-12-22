#include "smokemonkey.h"

#include "audiobox.h"
#include "editbox.h"
#include "grid.h"
#include "mainwindow.h"
#include "tabpanel.h"
#include "videobox.h"
#include "visualtools.h"

#include <QAbstractButton>
#include <QAbstractItemView>
#include <QApplication>
#include <QCheckBox>
#include <QComboBox>
#include <QContextMenuEvent>
#include <QDesktopServices>
#include <QDialog>
#include <QDir>
#include <QDoubleSpinBox>
#include <QElapsedTimer>
#include <QFile>
#include <QFileDialog>
#include <QLineEdit>
#include <QMenu>
#include <QMessageBox>
#include <QMouseEvent>
#include <QPlainTextEdit>
#include <QPointer>
#include <QRandomGenerator>
#include <QScrollBar>
#include <QSlider>
#include <QSpinBox>
#include <QTabBar>
#include <QTimer>
#include <QToolButton>
#include <QWheelEvent>

#include <cstdio>

namespace {
// Texts that tend to break what reads them
const char *const kTexts[] = {"", " ", "1", "-5", "0", "99999999999", "1e9", "(?<", "[a", ".*", "\\N", "a\\Nb",
                              "{\\pos(100,200)}", "{\\t(0,500,\\fs50)}", "{\\", "}{", "{\\p1}m 0 0 l 10 0 10 10{\\p0}",
                              "{\\k20}ka{\\k30}ra", "za\u017c\u00f3\u0142\u0107 g\u0119\u015bl\u0105", "\u65e5\u672c\u8a9e",
                              "\U0001F600", "{\\clip(1,2,300,400)}x", "{\\move(1,2,3,4)\\fad(100,100)}y", "&H00FF00&",
                              "0:00:05.00", "a,b;c|d", "\\1", "$1", "%1 %2"};

class Monkey : public QObject {
public:
    Monkey(MainWindow &w, quint32 seed, int steps)
        : QObject(&w), m_w(w), m_rnd(seed), m_left(steps), m_log(qEnvironmentVariable("FSED_SMOKE") + ".steps.txt") {
        if (!m_log.open(QIODevice::WriteOnly)) qWarning("monkey: no log");
        for (const QAction *a : w.findChildren<QAction *>())
            if (const QString id = a->objectName(); !id.isEmpty() && w.action(id) == a && !excluded(id)) m_ids << id;
        m_ids.sort();
        QTimer::singleShot(0, this, [this] { step(); });
    }

private:
    // What reaches past the test: files deleted by hand or sent to the bin, the network, other
    // programs, sounds, the home folder (a frame of an unsaved
    // script goes there), and the end of the run itself
    bool excluded(const QString &id) const {
        static const QStringList out{"exit", "removeTemp", "checkUpdates", "videoRemove", "videoMinimize",
                                     "openAutosave", "videoVolumeUp", "videoVolumeUpAlt", "noiseAudio"};
        return out.contains(id) || id.startsWith("recent") || (id.startsWith("saveFrame") && m_w.current()->path().isEmpty());
    }
    int below(int n) { return n > 0 ? int(m_rnd.bounded(n)) : 0; }
    bool chance(int percent) { return below(100) < percent; }
    template <class C>
    const auto &pick(const C &c) { return c[size_t(below(int(std::size(c))))]; }
    QString text() { return QString::fromUtf8(pick(kTexts)); }
    void note(const QString &what) {
        m_log.write((QString::number(m_left) + " " + what + "\n").toUtf8());
        m_log.flush(); // the last line names the step a crash was in
    }

    void step() {
        if (--m_left < 0) return finish();
        // asked for before the step: it may open a dialog, in whose own loop the next one runs
        const int wait = chance(5) ? 60 : 4;
        QTimer::singleShot(wait, this, [this, wait] {
            if (const qint64 late = m_clock.elapsed() - wait; late > 250) note(QString("  SLOW: %1 ms").arg(late));
            step();
        });
        m_clock.restart();
        if (QWidget *popup = QApplication::activePopupWidget()) return onPopup(popup);
        if (QWidget *modal = QApplication::activeModalWidget()) return onDialog(modal, true);
        m_modalSteps = 0;
        if (m_left % 250 == 0) checkHistory();
        QList<QWidget *> beside;
        for (QWidget *t : QApplication::topLevelWidgets())
            if (t->isVisible() && t != &m_w && t->isWindow() && t->windowType() != Qt::ToolTip) beside << t;
        if (!beside.isEmpty() && chance(40)) return onDialog(pick(beside), false);
        onWindow();
    }

    void onPopup(QWidget *popup) {
        auto *menu = qobject_cast<QMenu *>(popup);
        if (menu && chance(50)) {
            QList<QAction *> can;
            for (QAction *a : menu->actions())
                if (a->isEnabled() && !a->isSeparator() && !excluded(a->objectName())) can << a;
            // a menu inside is opened, a command run with the menu gone, as a click does it
            if (!can.isEmpty()) {
                QPointer<QAction> a = pick(can);
                note("menu entry " + a->text() + " <" + a->objectName() + ">");
                if (a->menu()) return menu->setActiveAction(a);
                menu->close();
                if (a) a->trigger();
                return;
            }
        }
        note("close popup");
        popup->close();
    }

    void onDialog(QWidget *d, bool modal) {
        const QString name = QString("%1 \"%2\"").arg(d->metaObject()->className(), d->windowTitle());
        if (auto *f = qobject_cast<QFileDialog *>(d)) {
            // never a folder of its own choice: a file of the test's folder, or nothing
            const bool take = chance(50) && f->fileMode() != QFileDialog::Directory;
            note((take ? "file dialog: take in " : "file dialog: cancel ") + name);
            if (take) {
                const QStringList files = QDir().entryList(QDir::Files);
                f->setDirectory(QDir::currentPath());
                f->selectFile(f->acceptMode() == QFileDialog::AcceptSave ? QString("made%1").arg(below(3))
                              : files.isEmpty()                          ? QString("none")
                                                                         : pick(files));
                static_cast<QDialog *>(f)->accept(); // public there only
            }
            if (d->isVisible()) f->reject();
            return;
        }
        if (auto *box = qobject_cast<QMessageBox *>(d)) {
            QAbstractButton *b = pick(box->buttons());
            note("answer " + b->text() + " to " + box->text().left(200).simplified());
            return b->click();
        }
        // a dialog is let go after a while, sooner the way its buttons do it
        if (++m_modalSteps > 25 && modal) {
            note("leave " + name);
            m_modalSteps = 0;
            if (auto *dlg = qobject_cast<QDialog *>(d)) dlg->reject();
            else d->close();
            return;
        }
        if (!modal && chance(4)) {
            note("close " + name);
            d->close();
            return;
        }
        poke(d, name);
    }

    // Changes a control of the window: a button pressed, a choice made, a value at its limits
    void poke(QWidget *root, const QString &name) {
        QList<QWidget *> can;
        for (QWidget *c : root->findChildren<QWidget *>()) {
            if (!c->isVisible() || !c->isEnabled() || c->window() != root->window()) continue;
            if (qobject_cast<QAbstractButton *>(c) || qobject_cast<QComboBox *>(c) || qobject_cast<QAbstractSpinBox *>(c) ||
                qobject_cast<QLineEdit *>(c) || qobject_cast<QPlainTextEdit *>(c) || qobject_cast<QTabBar *>(c) ||
                (qobject_cast<QSlider *>(c) && c->toolTip() != "Volume") || (qobject_cast<QAbstractItemView *>(c)))
                can << c;
        }
        if (can.isEmpty()) return;
        QWidget *c = pick(can);
        const QString what = QString("%1 in %2: ").arg(c->metaObject()->className(), name);
        if (auto *b = qobject_cast<QAbstractButton *>(c)) {
            const auto *tool = qobject_cast<QToolButton *>(b);
            if (tool && tool->defaultAction() && excluded(tool->defaultAction()->objectName())) return;
            // the settings' ticks for the types of files opened from Explorer: the user's registry
            if (qobject_cast<QCheckBox *>(b) && b->text().startsWith('.')) return;
            note(what + "press " + b->text() + " (" + b->toolTip().left(60).simplified() + ")");
            b->click();
        } else if (auto *box = qobject_cast<QComboBox *>(c)) {
            if (!box->count()) return;
            const int i = below(box->count());
            note(what + "choose " + box->itemText(i));
            box->setCurrentIndex(i);
            emit box->activated(i);
        } else if (auto *s = qobject_cast<QSpinBox *>(c)) {
            const int at[] = {s->minimum(), s->maximum(), s->value() + 1, s->value() - 1, below(200)};
            // the largest sizes and lengths are only slow, and there is nothing past a million to find
            const int v = std::clamp(pick(at), std::max(s->minimum(), -1000000), std::min(s->maximum(), 1000000));
            note(what + "set " + QString::number(v));
            s->setValue(v);
        } else if (auto *ds = qobject_cast<QDoubleSpinBox *>(c)) {
            const double at[] = {ds->minimum(), ds->maximum(), ds->value() + ds->singleStep(), below(200) / 3.0};
            const double v = pick(at);
            note(what + "set " + QString::number(v));
            ds->setValue(v);
            emit ds->editingFinished();
        } else if (auto *e = qobject_cast<QLineEdit *>(c)) {
            if (e->isReadOnly() || e->text().contains('/') || e->text().contains('\\')) return; // no other folder
            const QString t = text();
            note(what + "type " + t);
            e->setText(t);
            emit e->textEdited(t);
        } else if (auto *p = qobject_cast<QPlainTextEdit *>(c)) {
            if (p->isReadOnly()) return;
            const QString t = text();
            note(what + "insert " + t);
            p->insertPlainText(t);
        } else if (auto *tabs = qobject_cast<QTabBar *>(c)) {
            note(what + "tab");
            tabs->setCurrentIndex(below(tabs->count()));
        } else if (auto *sl = qobject_cast<QSlider *>(c)) {
            note(what + "slide");
            sl->setValue(sl->minimum() + below(sl->maximum() - sl->minimum() + 1));
        } else if (auto *v = qobject_cast<QAbstractItemView *>(c)) {
            if (!v->model() || !v->model()->rowCount()) return;
            const QModelIndex at = v->model()->index(below(v->model()->rowCount()), below(v->model()->columnCount()));
            note(what + "item " + at.data().toString().left(60));
            v->setCurrentIndex(at);
            if (at.flags() & Qt::ItemIsUserCheckable) v->model()->setData(at, chance(50) ? Qt::Checked : Qt::Unchecked, Qt::CheckStateRole);
            if (chance(20)) emit v->doubleClicked(at);
        }
    }

    Qt::KeyboardModifiers mods() {
        Qt::KeyboardModifiers m;
        if (chance(20)) m |= Qt::ControlModifier;
        if (chance(20)) m |= Qt::ShiftModifier;
        if (chance(10)) m |= Qt::AltModifier;
        return m;
    }

    void mouse(QWidget *v, const QString &name) {
        if (!v || !v->isVisible() || v->width() < 20 || v->height() < 20) return;
        const auto at = [&] { return QPointF(below(v->width()), below(v->height())); };
        const QPointF a = at();
        const Qt::MouseButton b = chance(75) ? Qt::LeftButton : chance(70) ? Qt::RightButton : Qt::MiddleButton;
        const auto m = mods();
        const auto send = [&](QEvent::Type t, QPointF p, Qt::MouseButton button, Qt::MouseButtons held) {
            QMouseEvent e(t, p, v->mapToGlobal(p), button, held, m);
            QApplication::sendEvent(v, &e);
        };
        const int kind = below(10);
        note(QString("%1 on %2 at %3,%4 button %5 mods %6")
                 .arg(kind == 0 ? "wheel" : kind == 1 ? "double-click" : kind < 5 ? "click" : "drag", name)
                 .arg(a.x()).arg(a.y()).arg(int(b)).arg(int(m)));
        if (kind == 0) {
            QWheelEvent e(a, v->mapToGlobal(a), {}, {0, chance(50) ? 120 : -120}, Qt::NoButton, m, Qt::NoScrollPhase, false);
            QApplication::sendEvent(v, &e);
            return;
        }
        QPointer<QWidget> alive(v);
        send(QEvent::MouseButtonPress, a, b, b);
        QPointF p = a;
        for (int k = kind < 5 ? 0 : 2 + below(5); k > 0 && alive; --k) send(QEvent::MouseMove, p = at(), Qt::NoButton, b);
        if (alive) send(QEvent::MouseButtonRelease, p, b, Qt::NoButton);
        if (kind == 1 && alive) {
            send(QEvent::MouseButtonDblClick, a, b, b);
            if (alive) send(QEvent::MouseButtonRelease, a, b, Qt::NoButton);
        }
        if (b == Qt::RightButton && kind < 5 && alive) {
            QContextMenuEvent e(QContextMenuEvent::Mouse, a.toPoint(), v->mapToGlobal(a.toPoint()));
            QApplication::sendEvent(v, &e);
        }
    }

    void key(QWidget *v, const QString &name) {
        if (!v || !v->isVisible()) return;
        static const int keys[] = {Qt::Key_Left, Qt::Key_Right, Qt::Key_Up, Qt::Key_Down, Qt::Key_Home, Qt::Key_End,
                                   Qt::Key_PageUp, Qt::Key_PageDown, Qt::Key_Return, Qt::Key_Tab, Qt::Key_Escape,
                                   Qt::Key_Delete, Qt::Key_Backspace, Qt::Key_Space, Qt::Key_A, Qt::Key_C, Qt::Key_D,
                                   Qt::Key_G, Qt::Key_S, Qt::Key_V, Qt::Key_X, Qt::Key_Z, Qt::Key_Backslash,
                                   Qt::Key_BraceLeft, Qt::Key_BraceRight, Qt::Key_ParenLeft, Qt::Key_1, Qt::Key_9, Qt::Key_F1};
        const int k = pick(keys);
        const auto m = mods();
        const QString t = k >= Qt::Key_Space && k < 0x7f && !(m & Qt::ControlModifier) ? QString(QChar(k)).toLower() : QString();
        note(QString("key %1 mods %2 in %3").arg(k, 0, 16).arg(int(m)).arg(name));
        QKeyEvent e(QEvent::KeyPress, k, m, t);
        QApplication::sendEvent(v, &e);
    }

    static QWidget *part(QWidget *in, const char *type) {
        for (QWidget *c : in->findChildren<QWidget *>())
            if (qstrcmp(c->metaObject()->className(), type) == 0 && c->isVisible()) return c;
        return nullptr;
    }

    void onWindow() {
        auto *t = m_w.current();
        const int n = int(t->s().row_count());
        QWidget *audio = part(t, "AudioView"), *edit = part(t, "SubsTextEdit");
        const int what = below(100);
        if (what < 30) {
            const QString id = pick(m_ids);
            if (id == "closeVideo" || id == "closeAudio" || id == "closeTab") // or there is soon nothing to test
                if (chance(80)) return;
            note("command " + id);
            if (QAction *a = m_w.action(id); a && a->isEnabled()) a->trigger();
        } else if (what < 38) {
            const QString id = pick(EditBox::keys()).id;
            note("edit command " + id);
            t->edit()->runCommand(id);
        } else if (what < 46) {
            const QString id = pick(AudioBox::keys()).id;
            note("audio command " + id);
            t->audio()->runCommand(id);
        } else if (what < 50) {
            const QString id = pick(VideoBox::keys()).id;
            if (excluded(id)) return;
            note("video command " + id);
            t->video()->runCommand(id);
        } else if (what < 58) {
            const int row = below(n);
            note(QString("line %1").arg(row));
            t->setActive(row);
        } else if (what < 63) {
            std::vector<size_t> rows;
            for (int k = below(12) + 1; k > 0 && n; --k) rows.push_back(size_t(below(n)));
            std::ranges::sort(rows);
            rows.erase(std::ranges::unique(rows).begin(), rows.end());
            note(QString("select %1 lines").arg(rows.size()));
            if (!rows.empty()) t->setSelection(rows, int(rows[size_t(below(int(rows.size())))]));
        } else if (what < 66) {
            const int tool = below(VisualTools::ToolCount);
            note(QString("tool %1").arg(tool));
            t->video()->tools()->setTool(tool);
        } else if (what < 74) {
            mouse(t->video()->view(), "video");
        } else if (what < 80) {
            mouse(audio, "audio");
        } else if (what < 85) {
            mouse(t->grid()->viewport(), "grid");
        } else if (what < 93) {
            QWidget *in[] = {t->grid(), edit, audio, t->video()->view()};
            const int k = below(4);
            const char *names[] = {"grid", "text", "audio", "video"};
            key(in[k], names[k]);
        } else if (edit && what < 95) {
            const QString s = text();
            note("write " + s);
            static_cast<QPlainTextEdit *>(edit)->insertPlainText(s);
        } else {
            poke(&m_w, "window");
        }
        // a script of few lines has little to go wrong: one of the test's files again
        if (const QStringList files = QDir().entryList({"*.ass"}, QDir::Files);
            !files.isEmpty() && m_w.current()->s().row_count() < 5 && chance(5)) {
            const QString f = pick(files);
            note("open " + f);
            m_w.openFile(QDir().absoluteFilePath(f));
        }
        if (t == m_w.current() && !m_w.current()->video()->hasVideo() && chance(5)) {
            note("dummy video and audio");
            m_w.current()->openDummyVideo("?dummy:23.976:3000:1280:720:47:163:254:c");
            m_w.current()->openBlankAudio(125000);
        }
    }

    // Everything undone and done again gives the lines there were
    void checkHistory() {
        auto &s = m_w.current()->s();
        const auto lines = [&] {
            std::vector<size_t> rows(s.row_count());
            for (size_t i = 0; i < rows.size(); ++i) rows[i] = i;
            return fs::q(s.copy_rows(fs::slice(rows)));
        };
        const QString before = lines();
        int steps = 0;
        while (s.can_undo() && s.undo()) ++steps;
        for (int k = 0; k < steps; ++k) s.redo();
        const QString after = lines();
        note(QString("history: %1 steps, %2 lines").arg(steps).arg(s.row_count()));
        m_w.current()->reselect();
        if (before == after) return;
        for (const auto &[name, text] : {std::pair("before", before), std::pair("after", after)})
            if (QFile f(qEnvironmentVariable("FSED_SMOKE") + "." + name + ".txt"); f.open(QIODevice::WriteOnly)) f.write(text.toUtf8());
        note("FAILED: undo and redo gave other lines");
        std::fprintf(stderr, "monkey: undo and redo gave other lines\n");
        QCoreApplication::exit(3);
        m_left = 0;
    }

    void finish() {
        note("done");
        while (QWidget *m = QApplication::activeModalWidget()) {
            if (auto *d = qobject_cast<QDialog *>(m)) d->reject();
            else m->close();
            if (QApplication::activeModalWidget() == m) break;
        }
        std::fprintf(stderr, "monkey: done\n");
        QCoreApplication::exit(0);
    }

    MainWindow &m_w;
    QRandomGenerator m_rnd;
    int m_left;
    int m_modalSteps = 0;
    QElapsedTimer m_clock; // since the last step began
    QFile m_log;
    QStringList m_ids;
};

// Links and folders the commands open: nowhere
class NoBrowser : public QObject {
    Q_OBJECT
public:
    using QObject::QObject;
public slots:
    void open(const QUrl &) {}
};
} // namespace

void startSmokeMonkey(MainWindow &w) {
    const QStringList a = qEnvironmentVariable("FSED_SMOKE_MONKEY").split(',');
    auto *nowhere = new NoBrowser(&w);
    for (const char *scheme : {"http", "https", "file"}) QDesktopServices::setUrlHandler(scheme, nowhere, "open");
    new Monkey(w, a.value(0).toUInt(), std::max(1, a.value(1, "2000").toInt()));
}

#include "smokemonkey.moc"
