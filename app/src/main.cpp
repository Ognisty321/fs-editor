#include "audiobox.h"
#include "dialogutil.h"
#include "editbox.h"
#include "associations.h"
#include "grid.h"
#include "icons.h"
#include "mainwindow.h"
#include "smokemonkey.h"
#include "tabpanel.h"
#include "theme.h"
#include "updates.h"
#include "videobox.h"
#include "visualtools.h"

#include <QAbstractButton>
#include <QApplication>
#include <QComboBox>
#include <QDialog>
#include <QDir>
#include <QDropEvent>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QLibraryInfo>
#include <QListWidget>
#include <QTreeWidget>
#include <QLockFile>
#include <QMenu>
#include <QMenuBar>
#include <QMessageBox>
#include <QMimeData>
#include <QMouseEvent>
#include <QFile>
#include <QScrollBar>
#include <QSettings>
#include <QSlider>
#include <QTabBar>
#include <QTabWidget>
#include <QTextEdit>
#include <QTimer>
#include <QToolTip>
#include <QPainter>
#include <QProxyStyle>
#include <QStyleOptionFrame>
#include <QStyleOptionSlider>
#include <QStyleOptionToolButton>
#include <QTranslator>
#include <QUrl>
#include <QWheelEvent>

#include <atomic>
#include <csignal>
#include <functional>
#include <numeric>
#include <cstdio>
#include <cwchar>
#include <ranges>
#include <string>
#include <thread>

#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#include <dbghelp.h>
#endif

static MainWindow *g_main = nullptr;

// Last chance for unsaved work (Aegisub saves on a fatal exception too): modified tabs go to
// the autosave folder, where File > Open autosave file lists them.
static void recoverTabs() {
    static std::atomic_flag once;
    if (once.test_and_set() || !g_main || !g_main->autosaveTabs()) return;
    const QString msg = QObject::tr("FS Editor has crashed. Unsaved subtitles were written to %1 "
                                    "and can be opened with File > Open autosave file.")
                            .arg(QDir::toNativeSeparators(autosaveDir()));
#ifdef _WIN32
    // a smoke run is unattended: a modal box would only hang it
    if (!qEnvironmentVariableIsSet("FSED_SMOKE"))
        MessageBoxW(nullptr, reinterpret_cast<const wchar_t *>(msg.utf16()), L"FS Editor", MB_OK | MB_ICONERROR);
#else
    std::fprintf(stderr, "%s\n", qPrintable(msg));
#endif
}

#ifdef _WIN32
// The module an address is in and its offset there ("d3d11.dll+0x1a5a"): what a frame is when the
// module has no symbols, where the name found is only that of the nearest export.
static std::string moduleOffset(const void *addr) {
    HMODULE mod = nullptr;
    wchar_t path[MAX_PATH] = L"";
    if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                            static_cast<LPCWSTR>(addr), &mod) ||
        !GetModuleFileNameW(mod, path, MAX_PATH))
        return "?";
    const wchar_t *name = std::wcsrchr(path, L'\\');
    char out[MAX_PATH + 32];
    std::snprintf(out, sizeof(out), "%ls+0x%llx", name ? name + 1 : path,
                  static_cast<unsigned long long>(reinterpret_cast<const char *>(addr) - reinterpret_cast<const char *>(mod)));
    return out;
}

// The symbols of this process, loaded once: release builds carry PDBs (RelWithDebInfo), so the
// stacks below are readable.
static HANDLE symbols() {
    static const HANDLE proc = [] {
        const HANDLE p = GetCurrentProcess();
        SymSetOptions(SYMOPT_LOAD_LINES | SYMOPT_UNDNAME);
        SymInitialize(p, nullptr, TRUE);
        return p;
    }();
    return proc;
}

// Those frames, innermost first, a line each: the module and offset, the function, the source line.
static void printFrames(std::FILE *to, void *const *frames, int n) {
    const HANDLE proc = symbols();
    alignas(SYMBOL_INFO) char buf[sizeof(SYMBOL_INFO) + 256];
    auto *sym = reinterpret_cast<SYMBOL_INFO *>(buf);
    for (int i = 0; i < n; ++i) {
        sym->SizeOfStruct = sizeof(SYMBOL_INFO);
        sym->MaxNameLen = 255;
        DWORD64 off = 0;
        IMAGEHLP_LINE64 line{sizeof(line)};
        DWORD loff = 0;
        const auto addr = DWORD64(frames[i]);
        const bool hasSym = SymFromAddr(proc, addr, &off, sym);
        const bool hasLine = SymGetLineFromAddr64(proc, addr, &loff, &line);
        std::fprintf(to, "  #%d %s %s %s:%lu\n", i, moduleOffset(frames[i]).c_str(), hasSym ? sym->Name : "?",
                     hasLine ? line.FileName : "", hasLine ? line.LineNumber : 0);
    }
    std::fflush(to);
}

// Print a symbolised stack of the current thread to stderr: what a crash report from a user says.
static void printStack() {
    void *frames[64];
    printFrames(stderr, frames, CaptureStackBackTrace(0, 64, frames, nullptr));
}

#ifdef _M_X64
// Where another thread is right now, innermost frame first: it is stopped for the walk, which
// reads only its registers and the unwind tables and takes no lock the stopped thread could be
// holding (the symbols are looked up after it runs again).
static int stackOf(HANDLE thread, void **frames, int most) {
    CONTEXT c{};
    c.ContextFlags = CONTEXT_CONTROL | CONTEXT_INTEGER;
    if (SuspendThread(thread) == DWORD(-1)) return 0;
    int n = 0;
    if (GetThreadContext(thread, &c))
        while (n < most && c.Rip) {
            frames[n++] = reinterpret_cast<void *>(c.Rip);
            DWORD64 base = 0;
            if (const auto fn = RtlLookupFunctionEntry(c.Rip, &base, nullptr)) {
                void *data = nullptr;
                DWORD64 establisher = 0;
                RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c.Rip, fn, &c, &data, &establisher, nullptr);
            } else { // a leaf: nothing of its own on the stack but where it returns to
                c.Rip = *reinterpret_cast<const DWORD64 *>(c.Rsp);
                c.Rsp += 8;
            }
        }
    ResumeThread(thread);
    return n;
}
#endif

static LONG WINAPI crashHandler(EXCEPTION_POINTERS *ep) {
    const EXCEPTION_RECORD &r = *ep->ExceptionRecord;
    std::fprintf(stderr, "fsed crashed: exception 0x%08lx at %p (%s)\n", r.ExceptionCode, r.ExceptionAddress,
                 moduleOffset(r.ExceptionAddress).c_str());
    // an access violation: what it did to which address
    if (r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION && r.NumberParameters >= 2)
        std::fprintf(stderr, "  %s address %p\n",
                     r.ExceptionInformation[0] == 0 ? "reading" : r.ExceptionInformation[0] == 1 ? "writing" : "executing",
                     reinterpret_cast<void *>(r.ExceptionInformation[1]));
    printStack();
    recoverTabs();
    return EXCEPTION_CONTINUE_SEARCH;
}
#endif

// The program's widget style: the platform's, with quieter group box frames and checked tool buttons
// (a solid accent fill hid their coloured icons), and scroll bars that keep their width. The Windows 11
// style draws a scroll bar as a two-pixel line and gives it its full width and its arrows only while
// the pointer is over it; here it is drawn that way all the time. Other styles are left as they are.
class ProgramStyle final : public QProxyStyle {
public:
    void drawComplexControl(ComplexControl cc, const QStyleOptionComplex *opt, QPainter *p,
                            const QWidget *w) const override {
        if (const auto *tb = cc == CC_ToolButton ? qstyleoption_cast<const QStyleOptionToolButton *>(opt) : nullptr;
            tb && (tb->state & State_On) && (tb->state & State_AutoRaise)) {
            const QRectF r = QRectF(tb->rect).adjusted(1, 1, -1, -1);
            const bool dark = tb->palette.color(QPalette::Window).lightness() < 128;
            p->save();
            p->setRenderHint(QPainter::Antialiasing);
            p->setPen(Qt::NoPen);
            p->setBrush(dark ? QColor(255, 255, 255, 41) : QColor(0, 0, 0, 31));
            p->drawRoundedRect(r, 4, 4);
            p->setBrush(tb->palette.color(QPalette::Accent));
            p->drawRoundedRect(QRectF(r.left() + 5, r.bottom() - 2, r.width() - 10, 2), 1, 1);
            p->restore();
            QStyleOptionToolButton o = *tb;
            o.state &= ~State_On;
            return QProxyStyle::drawComplexControl(cc, &o, p, w);
        }
        const auto *bar = cc == CC_ScrollBar ? qstyleoption_cast<const QStyleOptionSlider *>(opt) : nullptr;
        if (!bar || (bar->state & State_MouseOver) || !narrowsScrollBars())
            return QProxyStyle::drawComplexControl(cc, opt, p, w);
        QStyleOptionSlider o = *bar;
        o.state |= State_MouseOver;
        QProxyStyle::drawComplexControl(cc, &o, p, w);
    }
    void drawPrimitive(PrimitiveElement pe, const QStyleOption *opt, QPainter *p, const QWidget *w) const override {
        const auto *frame = pe == PE_FrameGroupBox ? qstyleoption_cast<const QStyleOptionFrame *>(opt) : nullptr;
        if (!frame || (frame->features & QStyleOptionFrame::Flat)) return QProxyStyle::drawPrimitive(pe, opt, p, w);
        QColor line = frame->palette.color(QPalette::WindowText);
        line.setAlpha(46);
        p->save();
        p->setRenderHint(QPainter::Antialiasing);
        p->setPen(line);
        p->setBrush(Qt::NoBrush);
        p->drawRoundedRect(QRectF(frame->rect).adjusted(0.5, 0.5, -0.5, -0.5), 4, 4);
        p->restore();
    }

private:
    bool narrowsScrollBars() const {
        if (m_narrows < 0) m_narrows = baseStyle()->name().compare(QLatin1String("windows11"), Qt::CaseInsensitive) == 0;
        return m_narrows > 0;
    }
    mutable int m_narrows = -1; // not asked yet: the base style exists only once the application does
};

// Aegisub's OnExceptionInMainLoop: an exception out of an event handler (a bridge error a slot
// missed) writes the autosaves and says so, and the app goes on instead of ending
class App final : public QApplication {
public:
    using QApplication::QApplication;
    bool notify(QObject *o, QEvent *e) override {
        try {
            return QApplication::notify(o, e);
        } catch (const std::exception &x) {
            failed(QString::fromUtf8(x.what()));
        } catch (...) {
            failed(QStringLiteral("unknown exception"));
        }
        return false;
    }

private:
    static void failed(const QString &what) {
        std::fprintf(stderr, "fsed: %s\n", qPrintable(what));
        if (g_main) g_main->autosaveTabs();
        if (!qEnvironmentVariableIsSet("FSED_SMOKE"))
            QMessageBox::critical(g_main, "FS Editor",
                                  QObject::tr("An error occurred: %1\n\nUnsaved subtitles were written to the "
                                              "autosave folder. Save your work and restart FS Editor.")
                                      .arg(what));
    }
};

// A panic on the GUI thread: the bridge aborts the process right after.
struct PanicRecovery final : fsb::PanicHandler {
    void fatal(rust::Str) const override { recoverTabs(); } // Rust already printed the message
};

// abort() (qFatal, the bridge after a panic) and, outside Windows, faults.
static void fatalSignal(int sig) {
    std::signal(sig, SIG_DFL);
    std::fprintf(stderr, "fsed: fatal signal %d\n", sig);
#ifdef _WIN32
    printStack();
#endif
    recoverTabs();
    std::raise(sig);
}

// The dialog a smoke action opened: a modal one, else the newest visible modeless one, else
// another window (a detached video).
static QWidget *smokeDialog(QWidget &w) {
    QWidget *top = QApplication::activeModalWidget();
    if (!top)
        for (auto *d : w.findChildren<QDialog *>())
            if (d->isVisible() && d->isWindow()) top = d; // not one docked in another (the style editor)
    if (!top)
        for (auto *t : QApplication::topLevelWidgets())
            if (t != &w && t->isVisible() && t->windowType() == Qt::Window) top = t;
    return top;
}

// FSED_CHECK_ASSOC=<file>: the file associations' registry writes, on a settings file instead
static bool checkAssoc(const QString &file) {
    QFile::remove(file);
    QSettings c(file, QSettings::IniFormat);
    c.setValue(".srt/Default", "Other.srt");
    assoc::set(c, "srt", true, "C:/fsed.exe");
    assoc::set(c, "ass", true, "C:/fsed.exe");
    const bool on = assoc::isOn(c, "srt") && !assoc::isOn(c, "ssa") && c.value(".srt/Default") == "FSEditor.srt" &&
                    c.value("FSEditor.srt/shell/open/command/Default") == "\"C:\\fsed.exe\" \"%1\"" &&
                    c.contains(".ass/OpenWithProgids/FSEditor.ass");
    assoc::set(c, "srt", false, {});
    assoc::set(c, "ass", false, {});
    const bool off = !assoc::isOn(c, "srt") && c.value(".srt/Default") == "Other.srt" && !c.contains(".ass/Default") &&
                     !c.contains(".srt/OpenWithProgids/FSEditor.srt") && !c.contains(".srt/FSEditor.Previous");
    std::fprintf(stderr, "assoc %s\n", on && off ? "ok" : "FAILED");
    return on && off;
}

int main(int argc, char **argv) {
#ifdef _WIN32
    SetUnhandledExceptionFilter(crashHandler);
#else
    for (int sig : {SIGSEGV, SIGBUS, SIGFPE, SIGILL}) std::signal(sig, fatalSignal);
#endif
    std::signal(SIGABRT, fatalSignal);
    fsb::install_panic_hook(std::make_unique<PanicRecovery>());
    // its file dialogs are answered by the test, which only reaches those Qt draws
    if (qEnvironmentVariableIsSet("FSED_SMOKE_MONKEY")) QApplication::setAttribute(Qt::AA_DontUseNativeDialogs);
    App app(argc, argv);
    if (const QString f = qEnvironmentVariable("FSED_CHECK_ASSOC"); !f.isEmpty()) return checkAssoc(f) ? 0 : 1;
    QApplication::setOrganizationName("FS Editor");
    QApplication::setApplicationName("FS Editor");
    QApplication::setApplicationDisplayName("FS Editor");
    QApplication::setApplicationVersion(FS_VERSION);
    QApplication::setWindowIcon(appIcon()); // every window and dialog, the About box's picture, the taskbar
    const bool smoke = qEnvironmentVariableIsSet("FSED_SMOKE");
    if (smoke) {
        // separate, fresh settings so smoke runs never touch the user's own, and with
        // FSED_SMOKE_NAME=n not each other's either: runs of different names can go side by side
        QApplication::setApplicationName(QString("FS Editor smoke test %1").arg(qEnvironmentVariable("FSED_SMOKE_NAME")).trimmed());
        QSettings st;
        st.clear();
        st.setValue("main/askSession", false);
        // FSED_SMOKE_SET="audio/spectrum=true;audio/karaoke=true"
        for (const QString &kv : qEnvironmentVariable("FSED_SMOKE_SET").split(';', Qt::SkipEmptyParts))
            if (const QString v = kv.section('=', 1); v.contains('|')) st.setValue(kv.section('=', 0, 0), v.split('|')); // a list
            else st.setValue(kv.section('=', 0, 0), v);
    }
    // UI language: main/language ("" follows the system), applied at startup
    const QString lang = QSettings().value("main/language").toString();
    const QLocale locale = lang.isEmpty() ? QLocale() : QLocale(lang);
    QTranslator own, qt;
    if (own.load(locale, "fsed", "_", ":/i18n")) app.installTranslator(&own);
    if (qt.load(locale, "qtbase", "_", ":/i18n") ||
        qt.load(locale, "qtbase", "_", QLibraryInfo::path(QLibraryInfo::TranslationsPath)))
        app.installTranslator(&qt);
    QApplication::setStyle(new ProgramStyle); // before the palette: a new style resets it
    theme::apply(theme::current(), false); // its window palette
    // Kainote's program font, when one is set
    if (const QVariant f = QSettings().value("main/programFont"); f.isValid()) QApplication::setFont(f.value<QFont>());
    MainWindow w;
    g_main = &w;
    w.show();
    // a run that did not close (power loss, a killed process, a crash) leaves its lock behind, and
    // the next start offers the autosaves (Kainote's session restore); a second instance has none
    QDir().mkpath(autosaveDir());
    QLockFile running(autosaveDir() + "/running.lock");
    const bool left = QFileInfo::exists(running.fileName());
    const bool crashed = running.tryLock(0) && left && !smoke &&
                         !QDir(autosaveDir()).entryList({"*.AUTOSAVE.ass"}, QDir::Files).isEmpty();
    // absolute: a script's folder is told to the macros, and the working directory may change
    QStringList files = app.arguments().mid(1);
    for (QString &f : files) f = QFileInfo(f).absoluteFilePath();
    // from the event loop: opening may ask a question (subtitles inside a video)
    QTimer::singleShot(0, &w, [&w, files, crashed] {
        if (crashed && QMessageBox::question(&w, "FS Editor",
                                             QObject::tr("FS Editor was not closed properly last time. Open one "
                                                         "of the autosaved subtitles?")) == QMessageBox::Yes)
            w.action("openAutosave")->trigger();
        if (!files.isEmpty()) w.openFiles(files);
        // Kainote's full screen for a video opened alone with the program
        if (files.size() == 1 && MainWindow::isVideoFile(files[0]) &&
            QSettings().value("video/fullscreenOnStart", false).toBool())
            w.current()->video()->setFullscreen(true);
        if (files.isEmpty() && QSettings().value("main/askSession", true).toBool()) w.action("loadSession")->trigger();
        updates::checkAtStart(&w);
    });
    // Smoke test: FSED_SMOKE=out.png grabs the window after loading and quits;
    // FSED_SMOKE_ROW selects a line first (seeks the video like a click).
    if (qEnvironmentVariableIsSet("FSED_SMOKE_ROW"))
        QTimer::singleShot(std::max(500, qEnvironmentVariableIntValue("FSED_SMOKE_MS") / 2), &w,
                           [&w] {
                w.current()->setActive(qEnvironmentVariableIntValue("FSED_SMOKE_ROW"));
                // FSED_SMOKE_TOOL=n picks a visual tool (VisualTools::Tool order)
                if (qEnvironmentVariableIsSet("FSED_SMOKE_TOOL"))
                    w.current()->video()->tools()->setTool(qEnvironmentVariableIntValue("FSED_SMOKE_TOOL"));
                // FSED_SMOKE_TYPE="ab" types at the end of the line's text; FSED_SMOKE_WHEEL="n,steps"
                // turns the wheel with Shift over its character n
                SubsTextEdit *text = nullptr;
                for (auto *te : w.findChildren<SubsTextEdit *>())
                    if (te->isVisible()) text = te;
                // FSED_SMOKE_SELECT=n selects n lines from the row on
                if (const int n = qEnvironmentVariableIntValue("FSED_SMOKE_SELECT"); n > 1) {
                    const int row = qEnvironmentVariableIntValue("FSED_SMOKE_ROW");
                    std::vector<size_t> rows(static_cast<size_t>(n));
                    std::iota(rows.begin(), rows.end(), size_t(row));
                    w.current()->setSelection(rows, row);
                }
                if (text && qEnvironmentVariableIsSet("FSED_SMOKE_TYPE")) {
                    text->setFocus();
                    text->moveCursor(QTextCursor::End);
                    for (const QChar ch : qEnvironmentVariable("FSED_SMOKE_TYPE")) {
                        QKeyEvent e(QEvent::KeyPress, 0, Qt::NoModifier, QString(ch));
                        QApplication::sendEvent(text, &e);
                    }
                }
                if (const QStringList wh = qEnvironmentVariable("FSED_SMOKE_WHEEL").split(','); text && wh.size() == 2) {
                    QTextCursor c(text->document());
                    c.setPosition(wh[0].toInt());
                    const QPointF at = text->cursorRect(c).center() + QPointF(1, 0);
                    QWheelEvent e(at, text->viewport()->mapToGlobal(at), {}, QPoint(0, 120 * wh[1].toInt()),
                                  Qt::NoButton, Qt::ShiftModifier, Qt::NoScrollPhase, false);
                    QApplication::sendEvent(text->viewport(), &e);
                }
                // FSED_SMOKE_EDITDBL=n: a left double-click on character n of the line's text
                if (qEnvironmentVariableIsSet("FSED_SMOKE_EDITDBL") && text) {
                    QTextCursor c(text->document());
                    c.setPosition(qEnvironmentVariableIntValue("FSED_SMOKE_EDITDBL"));
                    const QPointF at = text->cursorRect(c).center() + QPointF(2, 0);
                    for (const auto type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease,
                                            QEvent::MouseButtonDblClick, QEvent::MouseButtonRelease}) {
                        const bool up = type == QEvent::MouseButtonRelease;
                        QMouseEvent e(type, at, text->viewport()->mapToGlobal(at), Qt::LeftButton,
                                      up ? Qt::NoButton : Qt::LeftButton, Qt::NoModifier);
                        QApplication::sendEvent(text->viewport(), &e);
                    }
                }
                // FSED_SMOKE_AUDIO="x1,x2,b[,m]": a press at x1 dragged to x2 in the audio, in view
                // fractions; b: l, r or m button; m: a (Alt) or c (Ctrl)
                if (const QStringList a = qEnvironmentVariable("FSED_SMOKE_AUDIO").split(','); a.size() >= 3) {
                    auto *view = w.current()->audio()->findChild<AudioView *>();
                    const auto button = a[2] == "r" ? Qt::RightButton : a[2] == "m" ? Qt::MiddleButton : Qt::LeftButton;
                    const auto mods = a.value(3) == "a" ? Qt::AltModifier : a.value(3) == "c" ? Qt::ControlModifier : Qt::NoModifier;
                    const auto at = [&](double f) { return QPointF(f * view->width(), view->height() * 0.6); };
                    auto send = [&](QEvent::Type t, QPointF p, Qt::MouseButtons held) {
                        QMouseEvent e(t, p, view->mapToGlobal(p), button, held, mods);
                        QApplication::sendEvent(view, &e);
                    };
                    const double x1 = a[0].toDouble(), x2 = a[1].toDouble();
                    send(QEvent::MouseButtonPress, at(x1), button);
                    for (int k = 1; k <= 4; ++k) send(QEvent::MouseMove, at(x1 + (x2 - x1) * k / 4), button);
                    send(QEvent::MouseButtonRelease, at(x2), Qt::NoButton);
                }
                // FSED_SMOKE_AUDIOKEY="Shift+G", _VIDEOKEY="L", _EDITKEY="Ctrl+B": a key in the audio, video, line text
                const std::pair<const char *, QWidget *> keyTargets[] = {
                    {"FSED_SMOKE_AUDIOKEY", w.current()->audio()->findChild<AudioView *>()},
                    {"FSED_SMOKE_VIDEOKEY", w.current()->video()->view()},
                    {"FSED_SMOKE_EDITKEY",
                     w.current()->edit()->findChild<SubsTextEdit *>({}, Qt::FindDirectChildrenOnly)}};
                for (const auto &[var, view] : keyTargets)
                    for (const QKeySequence k(qEnvironmentVariable(var)); int i : std::views::iota(0, k.count())) {
                        QKeyEvent e(QEvent::KeyPress, k[i].key(), k[i].keyboardModifiers()); // "F, Esc": in turn
                        QApplication::sendEvent(view, &e);
                    }
                // FSED_SMOKE_TIME="0:00:10.05" types it over the line's start time, key by key, and notes the
                // time the line has then
                if (const QString keys = qEnvironmentVariable("FSED_SMOKE_TIME"); !keys.isEmpty()) {
                    auto *time = w.current()->edit()->findChild<TimeEdit *>();
                    time->setFocus();
                    time->setCursorPosition(0);
                    for (const QChar ch : keys) {
                        QKeyEvent e(QEvent::KeyPress, 0, Qt::NoModifier, QString(ch));
                        QApplication::sendEvent(time, &e);
                    }
                    std::fprintf(stderr, "start: %s, shown: %s\n",
                                 qPrintable(fs::fmtTime(w.current()->s().row(size_t(w.current()->active())).start)),
                                 qPrintable(time->displayText()));
                }
                // FSED_SMOKE_DBLCLICK="x,y": a left double-click on the video, in view fractions
                if (const QStringList d = qEnvironmentVariable("FSED_SMOKE_DBLCLICK").split(','); d.size() == 2) {
                    QWidget *view = w.current()->video()->view();
                    const QPointF p(d[0].toDouble() * view->width(), d[1].toDouble() * view->height());
                    QMouseEvent e(QEvent::MouseButtonDblClick, p, view->mapToGlobal(p), Qt::LeftButton,
                                  Qt::LeftButton, Qt::NoModifier);
                    QApplication::sendEvent(view, &e);
                }
                // FSED_SMOKE_GRIDCLICK="3,c": a left click on the third line shown in the grid ("c": with Ctrl)
                if (const QStringList g = qEnvironmentVariable("FSED_SMOKE_GRIDCLICK").split(','); g[0].toInt() > 0) {
                    QWidget *vp = w.current()->grid()->viewport();
                    const int h = w.current()->grid()->rowHeight();
                    const QPointF p(40, h * g[0].toInt() + h / 2);
                    const auto mods = g.value(1) == "c" ? Qt::ControlModifier : Qt::NoModifier;
                    QMouseEvent press(QEvent::MouseButtonPress, p, vp->mapToGlobal(p), Qt::LeftButton, Qt::LeftButton, mods);
                    QApplication::sendEvent(vp, &press);
                    QMouseEvent release(QEvent::MouseButtonRelease, p, vp->mapToGlobal(p), Qt::LeftButton, Qt::NoButton, mods);
                    QApplication::sendEvent(vp, &release);
                }
                // FSED_SMOKE_DRAG="x1,y1,x2,y2": a left-button drag on the video, in view fractions 0..1;
                // "x1,y1,x2,y2,z" zooms in a step first; "...;x1,y1,x2,y2" drags again; more pairs drag
                // through each point
                for (const QString &drag : qEnvironmentVariable("FSED_SMOKE_DRAG").split(';')) {
                    const QStringList d = drag.split(',');
                    if (d.size() < 4) return;
                    QWidget *view = w.current()->video()->view();
                    if (d.size() % 2) {
                        const QPointF c(view->width() / 2.0, view->height() / 2.0);
                        QWheelEvent e(c, view->mapToGlobal(c), {}, {0, 120}, Qt::NoButton, Qt::NoModifier,
                                      Qt::NoScrollPhase, false);
                        QApplication::sendEvent(view, &e);
                    }
                    const auto at = [&](int k) {
                        return QPointF(d[k].toDouble() * view->width(), d[k + 1].toDouble() * view->height());
                    };
                    auto send = [view](QEvent::Type t, QPointF p, Qt::MouseButtons held) {
                        QMouseEvent e(t, p, view->mapToGlobal(p), Qt::LeftButton, held, Qt::NoModifier);
                        QApplication::sendEvent(view, &e);
                    };
                    send(QEvent::MouseButtonPress, at(0), Qt::LeftButton);
                    const int last = (d.size() / 2 - 1) * 2;
                    for (int p = 2; p <= last; p += 2)
                        for (int k = 1; k <= 4; ++k) send(QEvent::MouseMove, at(p - 2) + (at(p) - at(p - 2)) * k / 4, Qt::LeftButton);
                    send(QEvent::MouseButtonRelease, at(last), Qt::NoButton);
                }
            });
    // FSED_SMOKE_KEYS="video:K;edit:Ctrl+B" presses each key with that panel in focus (video, audio,
    // grid, edit: the line's text, field: its first field one types in, slider: the video's, dialog:
    // the text field of the open dialog, as an assistant's), by the
    // way a real key goes: the panel is asked first, then the window's shortcuts, then the key is the
    // panel's. After each it notes the line, how many there are and the end of the line's text.
    if (const QString keys = qEnvironmentVariable("FSED_SMOKE_KEYS"); !keys.isEmpty())
        QTimer::singleShot(std::max(800, qEnvironmentVariableIntValue("FSED_SMOKE_MS") * 4 / 5), &w, [&w, keys] {
            for (const QString &entry : keys.split(';', Qt::SkipEmptyParts)) {
                auto *tab = w.current();
                const QString where = entry.section(':', 0, 0);
                QWidget *on = nullptr;
                if (where == "video") on = tab->video()->view();
                else if (where == "slider") on = tab->video()->findChild<QSlider *>(QString(), Qt::FindDirectChildrenOnly);
                else if (where == "audio") on = tab->audio()->findChild<AudioView *>();
                else if (where == "grid") on = tab->grid();
                else if (where == "edit") on = tab->edit()->findChild<SubsTextEdit *>({}, Qt::FindDirectChildrenOnly);
                else if (where == "field") {
                    for (auto *box : tab->edit()->findChildren<QComboBox *>())
                        if (!on && box->isEditable()) on = box;
                } else if (auto *top = where == "dialog" ? smokeDialog(w) : nullptr) {
                    on = top->findChild<SubsTextEdit *>();
                    if (!on) on = top->findChild<QLineEdit *>();
                }
                const QKeySequence seq(entry.section(':', 1));
                if (!on || seq.isEmpty()) continue;
                on->setFocus();
                if (auto *line = qobject_cast<SubsTextEdit *>(on)) line->moveCursor(QTextCursor::End);
                const QKeyCombination k = seq[0];
                const auto mods = k.keyboardModifiers();
                // a digit with Shift comes as the character it types, its key by the system's own code
                int key = k.key();
                quint32 scan = 0, vk = 0;
                if (mods == Qt::ShiftModifier && key >= Qt::Key_0 && key <= Qt::Key_9) {
                    const int digit = key - Qt::Key_0;
                    vk = quint32(key);
                    scan = quint32(digit ? digit + 9 : 19);
                    key = ")!@#$%^&*("[digit];
                }
                QString typed;
                if (!(mods & (Qt::ControlModifier | Qt::AltModifier)) && key < Qt::Key_Escape) typed = QChar(ushort(key));
                if (!(mods & Qt::ShiftModifier)) typed = typed.toLower();
                QKeyEvent ask(QEvent::ShortcutOverride, key, mods, scan, vk, 0, typed);
                ask.ignore();
                QApplication::sendEvent(on, &ask);
                if (ask.isAccepted() || !w.runHotkey(&ask, KeyContext::Everywhere)) {
                    QKeyEvent press(QEvent::KeyPress, key, mods, scan, vk, 0, typed);
                    QApplication::sendEvent(on, &press);
                }
                const int row = w.current()->active();
                const QString text = row < 0 ? QString() : fs::q(w.current()->s().row(size_t(row)).text);
                const auto *box = qobject_cast<QComboBox *>(on);
                std::fprintf(stderr, "key %s: line %d of %d, text %s, field %s\n", qPrintable(entry), row + 1,
                             int(w.current()->s().row_count()), qPrintable(text.right(12)),
                             box ? qPrintable(box->currentText()) : "-");
            }
        });
    // FSED_SMOKE_ACTION runs a menu command by id ("a;b" one after the other); a modal dialog
    // it opens is grabbed instead. A number among them ("a;500;b") waits so many ms, for what the
    // command before does with the window painted in between.
    if (const QString ids = qEnvironmentVariable("FSED_SMOKE_ACTION"); !ids.isEmpty())
        QTimer::singleShot(std::max(700, qEnvironmentVariableIntValue("FSED_SMOKE_MS") * 2 / 3), &w, [&w, ids] {
            int at = 0;
            for (const QString &id : ids.split(';')) {
                bool wait = false;
                if (const int ms = id.toInt(&wait); wait) at += ms;
                else if (auto *a = w.action(id); a && at) QTimer::singleShot(at, a, &QAction::trigger);
                else if (a) a->trigger();
            }
        });
    // FSED_SMOKE_HOTKEYS=file imports that hotkey.json of Aegisub's, up to the question what to change
    if (const QString f = qEnvironmentVariable("FSED_SMOKE_HOTKEYS"); !f.isEmpty())
        QTimer::singleShot(std::max(600, qEnvironmentVariableIntValue("FSED_SMOKE_MS") / 3), &w,
                           [&w, f] { w.importAegisubHotkeys(f, &w); });
    // FSED_SMOKE_MENU="Automation" opens that menu of the window, or a submenu of it, by its title;
    // "video>Audio streams" opens the video's context menu with that submenu shown ("tabs>..." the
    // tab bar's, "edit:7>..." the line text's at its character 7), more ">" for submenus in it; an
    // item at the end is picked, then the menu is shown again FSED_SMOKE_REOPEN ms later (1500), or
    // the next of the paths "a>b|c>d" opened instead
    static std::function<void(QString)> contextMenu;
    static QStringList nextMenus;
    static std::function<void(QString, int, int)> walk;
    // the menu shows once the main thread is free (a load reports progress): tried till then
    walk = [](const QString &path, int level, int tries) {
        const QStringList parts = path.split('>');
        auto *m = qobject_cast<QMenu *>(QApplication::activePopupWidget());
        QAction *a = nullptr;
        for (auto *x : m ? m->actions() : QList<QAction *>())
            if (fs::plainText(x->text()) == parts[level]) a = x;
        if (!a) {
            if (tries > 0) QTimer::singleShot(300, [path, level, tries] { walk(path, level, tries - 1); });
            return;
        }
        if (!a->menu()) {
            for (int k = 0; k < 10 && QApplication::activePopupWidget(); ++k) QApplication::activePopupWidget()->close();
            a->trigger();
            const int wait = qEnvironmentVariableIsSet("FSED_SMOKE_REOPEN") ? qEnvironmentVariableIntValue("FSED_SMOKE_REOPEN") : 1500;
            const QString next = nextMenus.isEmpty() ? parts.mid(0, level).join('>') : nextMenus.takeFirst();
            return QTimer::singleShot(wait, [next] { contextMenu(next); });
        }
        m->setActiveAction(a);
        QKeyEvent right(QEvent::KeyPress, Qt::Key_Right, Qt::NoModifier);
        QApplication::sendEvent(m, &right);
        if (level + 1 < parts.size()) QTimer::singleShot(300, [path, level] { walk(path, level + 1, 40); });
    };
    contextMenu = [&w](const QString &path) {
        const QString target = path.section('>', 0, 0);
        QWidget *on = nullptr;
        QPoint at;
        if (target == "video") {
            on = w.current()->video()->view();
            at = on->rect().center();
        } else if (target == "tabs") {
            for (auto *bar : w.findChildren<QTabBar *>())
                if (!on && bar->isVisible() && bar->contextMenuPolicy() == Qt::CustomContextMenu &&
                    qobject_cast<QTabWidget *>(bar->parentWidget()))
                    on = bar, at = bar->tabRect(0).center();
        } else if (target.startsWith("edit:")) {
            for (auto *te : w.findChildren<SubsTextEdit *>())
                if (te->isVisible()) {
                    QTextCursor c = te->textCursor();
                    c.setPosition(target.mid(5).toInt());
                    on = te->viewport(), at = te->cursorRect(c).center();
                }
        }
        if (!on) return;
        if (path.contains('>')) QTimer::singleShot(300, &w, [path] { walk(path, 1, 40); });
        QContextMenuEvent e(QContextMenuEvent::Mouse, at, on->mapToGlobal(at));
        QApplication::sendEvent(on, &e); // the menu runs in here till the shot
    };
    if (const QString title = qEnvironmentVariable("FSED_SMOKE_MENU"); !title.isEmpty())
        QTimer::singleShot(std::max(700, qEnvironmentVariableIntValue("FSED_SMOKE_MS") * 2 / 3), &w, [&w, title] {
            if (title.startsWith("video") || title.startsWith("tabs") || title.startsWith("edit:")) {
                nextMenus = title.split('|');
                return contextMenu(nextMenus.takeFirst());
            }
            for (auto *m : w.findChildren<QMenu *>())
                if (fs::plainText(m->title()) == title) return m->popup(w.mapToGlobal(QPoint(0, 30)));
        });
    // FSED_SMOKE_SEEK="0.5" clicks the video's seek bar halfway ("0.5,s": with Shift); "w,-1" turns
    // the wheel over it a notch down ("w,-1,s": with Shift)
    if (const QStringList a = qEnvironmentVariable("FSED_SMOKE_SEEK").split(','); !a[0].isEmpty())
        QTimer::singleShot(std::max(700, qEnvironmentVariableIntValue("FSED_SMOKE_MS") * 2 / 3), &w, [&w, a] {
            auto *bar = w.current()->video()->findChild<QSlider *>(QString(), Qt::FindDirectChildrenOnly);
            const auto mods = a.back() == "s" ? Qt::ShiftModifier : Qt::NoModifier;
            const QPointF p(a[0] == "w" ? bar->width() / 2.0 : a[0].toDouble() * bar->width(), bar->height() / 2.0);
            if (a[0] == "w" && a.size() > 1) {
                QWheelEvent e(p, bar->mapToGlobal(p), {}, {0, 120 * a[1].toInt()}, Qt::NoButton, mods, Qt::NoScrollPhase,
                              false);
                QApplication::sendEvent(bar, &e);
                return;
            }
            QMouseEvent press(QEvent::MouseButtonPress, p, bar->mapToGlobal(p), Qt::LeftButton, Qt::LeftButton, mods);
            QApplication::sendEvent(bar, &press);
            QMouseEvent release(QEvent::MouseButtonRelease, p, bar->mapToGlobal(p), Qt::LeftButton, Qt::NoButton, mods);
            QApplication::sendEvent(bar, &release);
        });
    // FSED_SMOKE_DROP=file drops it onto the line edit box, like a file dragged from the desktop.
    if (const QString f = qEnvironmentVariable("FSED_SMOKE_DROP"); !f.isEmpty())
        QTimer::singleShot(std::max(600, qEnvironmentVariableIntValue("FSED_SMOKE_MS") / 3), &w, [&w, f] {
            QMimeData md;
            md.setUrls({QUrl::fromLocalFile(f)});
            QWidget *target = &w;
            for (auto *te : w.findChildren<QTextEdit *>())
                if (te->isVisible()) target = te->viewport();
            // Qt only delivers a drop to the widget that accepted the drag enter
            QDragEnterEvent enter(QPointF(5, 5), Qt::CopyAction, &md, Qt::LeftButton, Qt::NoModifier);
            QApplication::sendEvent(target, &enter);
            QDropEvent drop(QPointF(5, 5), Qt::CopyAction, &md, Qt::LeftButton, Qt::NoModifier);
            QApplication::sendEvent(target, &drop);
        });
    // FSED_SMOKE_CLICK="Check" presses that button in the open dialog, else in the main window;
    // "Replace;Close" presses one after the other, a button goes by its text or its tooltip;
    // "^" closes the dialog (to shoot the main window after a non-modal one); "Sort#2" presses the
    // second such button; a text no button has selects the list and tree items and the tabs with it; "~500"
    // waits half a second (for a search on a worker); "Edit@" presses Edit with the rest pressed half
    // a second later, in the modal dialog it opens. "+Bold" presses it with Shift (by its text or tooltip),
    // "?Bold" writes the tooltip it shows to <shot>.txt. FSED_SMOKE_CLICK_MS is when, in place of
    // five sixths of the time to the shot: early, for a question a file asks as it opens.
    static std::function<void(QStringList)> clicks;
    clicks = [&w](QStringList texts) {
            while (!texts.isEmpty()) {
                QString text = texts.takeFirst();
                if (text.endsWith('@')) {
                    text.chop(1);
                    QTimer::singleShot(500, &w, [rest = texts] { clicks(rest); });
                    texts.clear();
                }
                if (text.startsWith('~')) {
                    // from a timer, not a loop of its own: a modal dialog that opened meanwhile would
                    // keep such a loop from ending before the dialog closed
                    QTimer::singleShot(text.mid(1).toInt(), &w, [rest = texts] { clicks(rest); });
                    return;
                }
                const QChar how = text.startsWith('+') || text.startsWith('?') ? text[0] : QChar();
                if (!how.isNull()) text.remove(0, 1);
                QWidget *top = smokeDialog(w);
                if (text == "^" && top) top->close();
                int nth = 1;
                if (const int h = int(text.lastIndexOf('#')); h > 0 && text.mid(h + 1).toInt() > 0)
                    nth = text.mid(h + 1).toInt(), text.truncate(h);
                bool clicked = false;
                for (auto *b : (top ? top : &w)->findChildren<QAbstractButton *>())
                    if ((b->text() == text || b->toolTip() == text) &&
                        b->isVisible() && --nth == 0) {
                        const QPoint c = b->rect().center();
                        if (how == '+') {
                            QMouseEvent press(QEvent::MouseButtonPress, c, b->mapToGlobal(c), Qt::LeftButton,
                                              Qt::LeftButton, Qt::ShiftModifier);
                            QApplication::sendEvent(b, &press);
                        } else if (how == '?') {
                            QHelpEvent help(QEvent::ToolTip, c, b->mapToGlobal(c));
                            QApplication::sendEvent(b, &help);
                            QFile f(qEnvironmentVariable("FSED_SMOKE") + ".txt");
                            if (f.open(QIODevice::WriteOnly | QIODevice::Append)) f.write((QToolTip::text() + QChar(10)).toUtf8());
                        } else {
                            b->click();
                        }
                        clicked = true;
                        break;
                    }
                if (!clicked) {
                    for (auto *l : (top ? top : &w)->findChildren<QListWidget *>())
                        for (auto *it : l->findItems(text, Qt::MatchExactly)) l->setCurrentItem(it, QItemSelectionModel::Select);
                    for (auto *t : (top ? top : &w)->findChildren<QTreeWidget *>())
                        for (auto *it : t->findItems(text, Qt::MatchExactly | Qt::MatchRecursive)) {
                            t->setCurrentItem(it);
                            t->scrollToItem(it);
                        }
                    for (auto *tb : (top ? top : &w)->findChildren<QTabBar *>())
                        for (int i = 0; i < tb->count(); ++i)
                            if (tb->tabText(i) == text) tb->setCurrentIndex(i);
                }
            }
        };
    if (const QString texts = qEnvironmentVariable("FSED_SMOKE_CLICK"); !texts.isEmpty())
        QTimer::singleShot(qEnvironmentVariableIsSet("FSED_SMOKE_CLICK_MS")
                               ? qEnvironmentVariableIntValue("FSED_SMOKE_CLICK_MS")
                               : std::max(800, qEnvironmentVariableIntValue("FSED_SMOKE_MS") * 5 / 6),
                           &w, [texts] { clicks(texts.split(';')); });
    // FSED_SMOKE_BENCH=out.txt times, on the file loaded, what the window does over and over: a
    // change shown, a repaint of the grid, a line change, a key typed, an undo, a page scrolled.
    // Each run counts the events it queued (repaints, 0 ms timers) too.
    if (const QString out = qEnvironmentVariable("FSED_SMOKE_BENCH"); !out.isEmpty())
        QTimer::singleShot(std::max(700, qEnvironmentVariableIntValue("FSED_SMOKE_MS") * 2 / 3), &w, [&w, out] {
            QFile f(out);
            if (!f.open(QIODevice::WriteOnly)) return;
            auto *tab = w.current();
            const auto time = [&f](const char *what, int runs, const std::function<void(int)> &run) {
                std::vector<qint64> ns;
                for (int k = 0; k < runs; ++k) {
                    QElapsedTimer t;
                    t.start();
                    run(k);
                    QCoreApplication::processEvents();
                    ns.push_back(t.nsecsElapsed());
                }
                std::ranges::sort(ns);
                f.write(QString("%1: median %2 ms, worst %3 ms\n")
                            .arg(what)
                            .arg(double(ns[ns.size() / 2]) / 1e6, 0, 'f', 3)
                            .arg(double(ns.back()) / 1e6, 0, 'f', 3)
                            .toUtf8());
            };
            const int n = int(tab->s().row_count());
            f.write(QString("rows: %1\n").arg(n).toUtf8());
            auto *grid = tab->grid();
            const auto repaint = [grid](int) { grid->viewport()->repaint(); };
            time("change shown", 7, [tab](int) { tab->changed(); });
            time("grid repaint", 15, repaint);
            time("line change", 40, [tab, n](int k) { tab->setActive(std::min(n - 1, n / 2 + k)); });
            SubsTextEdit *text = nullptr;
            for (auto *te : w.findChildren<SubsTextEdit *>())
                if (te->isVisible()) text = te;
            if (text) {
                text->setFocus();
                text->moveCursor(QTextCursor::End);
                time("key typed", 40, [text](int k) {
                    QKeyEvent e(QEvent::KeyPress, 0, Qt::NoModifier, QString(QChar('a' + k % 26)));
                    QApplication::sendEvent(text, &e);
                });
            }
            time("undo", 3, [tab](int) { tab->undo(); });
            time("redo", 3, [tab](int) { tab->redo(); });
            auto *bar = grid->verticalScrollBar();
            time("page scrolled", 30, [bar, grid](int) {
                bar->setValue(bar->value() + bar->pageStep());
                grid->viewport()->repaint();
            });
            std::vector<size_t> all(static_cast<size_t>(n));
            std::iota(all.begin(), all.end(), size_t(0));
            time("select all", 3, [tab, &all, n](int) { tab->setSelection(all, n / 2); });
            time("grid repaint, all selected", 15, repaint);
            time("change shown, all selected", 5, [tab](int) { tab->changed(); });
        });
    // FSED_SMOKE_MENUS=out.txt writes the menu bar as a tree, a line per entry: its text, the
    // command's id, its keys, "[x]" or "[ ]" where it is a check. What a menu holds, without a
    // shot of each.
    if (const QString out = qEnvironmentVariable("FSED_SMOKE_MENUS"); !out.isEmpty())
        QTimer::singleShot(std::max(600, qEnvironmentVariableIntValue("FSED_SMOKE_MS") / 2), &w, [&w, out] {
            QFile f(out);
            if (!f.open(QIODevice::WriteOnly)) return;
            const std::function<void(const QMenu *, int)> entries = [&](const QMenu *m, int depth) {
                for (const QAction *a : m->actions()) {
                    QString line = QString(depth * 2, ' ');
                    if (a->isSeparator()) {
                        line += "----";
                    } else {
                        line += a->text().remove('&');
                        if (!a->objectName().isEmpty()) line += "  <" + a->objectName() + ">";
                        if (const QString k = QKeySequence::listToString(a->shortcuts()); !k.isEmpty()) line += "  " + k;
                        if (a->isCheckable()) line += a->isChecked() ? "  [x]" : "  [ ]";
                    }
                    f.write((line + QChar(10)).toUtf8());
                    if (a->menu()) entries(a->menu(), depth + 1);
                }
            };
            for (const QAction *top : w.menuBar()->actions()) {
                f.write((top->text().remove('&') + QChar(10)).toUtf8());
                if (top->menu()) entries(top->menu(), 1);
            }
        });
    // FSED_SMOKE_STALLS=out.txt notes every time the window's thread stayed away from its event
    // loop for over 50 ms (a 10 ms timer that came late), and when since the start: what freezes
    // the window while a file opens. A dialog waiting for its answer runs the loop and is no stall.
    // Its last line, written with the shot, is what the tab held then, and after a playback how
    // many of the frames gone through were shown. FSED_SMOKE_STALL_MS is another limit than 50.
    // With FSED_SMOKE_STALL_STACK=1 (Windows on x64) each stall comes with where the thread was
    // when it had been away for that long, and again after each further limit: its stack then,
    // innermost frame first. A long stall sampled with a short limit is a profile of it.
    if (const QString out = qEnvironmentVariable("FSED_SMOKE_STALLS"); !out.isEmpty()) {
        auto *tick = new QTimer(&w);
        tick->setTimerType(Qt::PreciseTimer);
        const auto since = std::make_shared<QElapsedTimer>();
        since->start();
        // when the loop last ran; read by the thread that watches for a stall too
        const auto last = std::make_shared<std::atomic<qint64>>(0);
        const int limit = qEnvironmentVariableIsSet("FSED_SMOKE_STALL_MS") ? qEnvironmentVariableIntValue("FSED_SMOKE_STALL_MS") : 50;
        QObject::connect(tick, &QTimer::timeout, &w, [out, since, last, limit] {
            const qint64 now = since->elapsed(), before = last->load();
            if (QFile f(out); now - before > limit && f.open(QIODevice::WriteOnly | QIODevice::Append))
                f.write(QString("at %1 ms: %2 ms" + QString(QChar(10))).arg(before).arg(now - before).toUtf8());
            last->store(now);
        });
        tick->start(10);
#if defined(_WIN32) && defined(_M_X64)
        if (qEnvironmentVariableIntValue("FSED_SMOKE_STALL_STACK") > 0) {
            symbols(); // loaded before a thread is ever stopped: loading them takes locks
            HANDLE gui = nullptr;
            DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &gui, 0, FALSE, DUPLICATE_SAME_ACCESS);
            std::thread([gui, out = out.toStdWString(), since, last, limit] {
                qint64 stall = -1, sampled = 0; // the stall last sampled, and when
                for (;;) {
                    Sleep(1);
                    const qint64 before = last->load(), now = since->elapsed();
                    if (now - (before == stall ? sampled : before) <= limit) continue;
                    stall = before;
                    sampled = now;
                    void *frames[40];
                    const int n = stackOf(gui, frames, 40);
                    if (std::FILE *f = nullptr; _wfopen_s(&f, out.c_str(), L"ab") == 0 && f) {
                        std::fprintf(f, " %lld ms after %lld ms it was in\n", static_cast<long long>(now - before),
                                     static_cast<long long>(before));
                        printFrames(f, frames, n);
                        std::fclose(f);
                    }
                }
            }).detach();
        }
#endif
    }
    // FSED_SMOKE_MONKEY="seed,steps" uses the window at random instead of taking the shot
    if (qEnvironmentVariableIsSet("FSED_SMOKE_MONKEY"))
        QTimer::singleShot(std::max(1000, qEnvironmentVariableIntValue("FSED_SMOKE_MS")), &w, [&w] { startSmokeMonkey(w); });
    else if (const QString out = qEnvironmentVariable("FSED_SMOKE"); !out.isEmpty())
        QTimer::singleShot(std::max(1000, qEnvironmentVariableIntValue("FSED_SMOKE_MS")), &w, [&w, out] {
            QWidget *shot = smokeDialog(w);
            if (!shot) shot = &w;
            if (QFile f(qEnvironmentVariable("FSED_SMOKE_STALLS")); !f.fileName().isEmpty() && f.open(QIODevice::WriteOnly | QIODevice::Append))
                f.write(QString("at the shot: %1 lines, video %2 (%3)" + QString(QChar(10)))
                            .arg(w.current()->s().row_count())
                            .arg(w.current()->video()->wanted(), w.current()->video()->path().isEmpty() ? "opening" : "open")
                            .toUtf8());
            if (const auto [shown, due] = w.current()->video()->playTally(); due > 0)
                if (QFile f(qEnvironmentVariable("FSED_SMOKE_STALLS")); f.open(QIODevice::WriteOnly | QIODevice::Append))
                    f.write(QString("played: %1 of %2 frames shown" + QString(QChar(10))).arg(shown).arg(due).toUtf8());
            // the audio open then, which a shot cannot tell (a track still loading looks like silence)
            if (auto *au = w.current()->audio(); !au->path().isEmpty()) {
                QFile f(out + ".txt");
                if (f.open(QIODevice::WriteOnly | QIODevice::Append))
                    f.write(QString("audio %1 track %2" + QString(QChar(10))).arg(au->path()).arg(au->track()).toUtf8());
            }
            // tool tips and popups over it are windows of their own: drawn where they are, the shot
            // grown to take in those reaching past it
            QList<QWidget *> pops;
            const QRect own(shot->mapToGlobal(QPoint()), shot->size());
            QRect all = own;
            for (QWidget *pop : QApplication::topLevelWidgets())
                if (const QRect r(pop->mapToGlobal(QPoint()), pop->size());
                    pop->isVisible() && (pop->windowType() == Qt::ToolTip || pop->windowType() == Qt::Popup) && r.intersects(own))
                    pops << pop, all |= r;
            QPixmap px(all.size());
            px.fill(Qt::black);
            {
                QPainter p(&px);
                p.drawPixmap(shot->mapToGlobal(QPoint()) - all.topLeft(), shot->grab());
                for (QWidget *pop : pops) p.drawPixmap(pop->mapToGlobal(QPoint()) - all.topLeft(), pop->grab());
            }
            px.save(out);
            QApplication::exit(0);
        });
    const int rc = app.exec();
    g_main = nullptr; // the window is being destroyed: nothing left to recover
    return rc;
}
