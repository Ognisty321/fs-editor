// Main window in the Kainote layout: menu bar, vertical toolbar on the left,
// tabs (one TabPanel per subtitle file) with the tab bar at the bottom and a
// 9-field status bar. Every command is a QAction with a stable id that the
// menus, the toolbar and the hotkey settings share.
#pragma once

#include "bridge.h"

#include <QKeySequence>
#include <QList>
#include <QMainWindow>
#include <QPointer>
#include <QMap>
#include <QSet>
#include <functional>
#include <span>
#include <vector>

class TabPanel;
class QFileSystemWatcher;
class QSplitter;
class QTabWidget;
class QToolBar;
class QLabel;
class FindDialog;
class StyleManager;
class GuiAutomationHost;
class QKeyEvent;

// A command of a panel's own keys (Kainote's audio and video hotkeys): the hotkey editor lists them,
// and they run while that panel has the keyboard
struct PanelKey {
    const char *id, *name, *key; // name: translated in the panel's own context
};

// Where a key runs its command, as Aegisub's hotkey contexts: everywhere (its "Default"), or only
// while that panel has the keyboard. A key of the panel comes before the same key everywhere.
enum class KeyContext { Everywhere, Video, Audio, Grid, EditBox, StylingAssistant, TranslationAssistant };

struct KeyBinding {
    KeyContext context;
    QKeySequence key;
    bool operator==(const KeyBinding &) const = default;
};

class MainWindow : public QMainWindow {
    Q_OBJECT
public:
    // -1: cancelled
    int pickTrack(const rust::Vec<fsb::SubTrack> &tracks, const QString &question, const QString &title = {});
    static QString trackName(const fsb::SubTrack &t); // "#index  codec [language]  title"
    bool maybeSave(TabPanel *tab); // false: cancelled
    MainWindow();
    ~MainWindow() override;

    TabPanel *current() const;
    QList<TabPanel *> tabs() const;
    // The tabs whose files the program itself wrote anew on disk (replace in files) read them
    // again; one with changes of its own is asked first.
    void rereadChanged();
    static bool isVideoFile(const QString &path); // by its extension
    void showPanel(TabPanel *t); // brings its tab to the front
    TabPanel *newTab();
    // Opens subtitles, video, audio or keyframes by extension.
    void openFile(const QString &path, const QString &encoding = {});
    void openFiles(QStringList files);
    // Copies modified tabs to autosaveDir(); true if any file was written. With !wait the files
    // are written on a worker and true means one was started.
    bool autosaveTabs(bool wait = true);

    QAction *action(const QString &id) const { return m_actions.value(id); }
    // The command the key is bound to in that context itself, nullptr if none: a numpad key's own
    // first ("Num+4"), else the same key of the main keyboard; the numpad's Enter is Enter
    QAction *hotkey(const QKeyEvent *e, KeyContext context) const;
    // Runs that command, false if there is none; one of the panel's own keys goes to `own` by its
    // id, for the panel that has the keyboard to run it
    bool runHotkey(const QKeyEvent *e, KeyContext context, const std::function<void(const QString &)> &own = {}) const;
    // the command's keys that work in that context, its own there first (Aegisub's get_hotkey_strs)
    QString keysIn(const QString &id, KeyContext context) const;
    QMenu *recentMenu(const QString &kind);
    void addRecent(const QString &kind, const QString &path);

    // Enter answers No, unless the question only offers something (enterIsYes)
    bool confirm(const QString &msg, bool enterIsYes = false);
    void status(const QString &msg);
    void error(const QString &msg);
    void log(const QString &text); // the log window, shown when text is not blank
    void editStyle(const QString &name);
    // Aegisub's hotkey.json: its keys are set here once the person has seen what they change
    void importAegisubHotkeys(const QString &path, QWidget *parent);
    // Offers the scripts the tab's file lists ("Automation Scripts") that are not loaded yet.
    void loadLocalScripts(TabPanel *t);
    void pasteTranslation();
    void updateStatus();

protected:
    void closeEvent(QCloseEvent *) override;
    bool eventFilter(QObject *o, QEvent *e) override;
    void dragEnterEvent(QDragEnterEvent *) override;
    void dropEvent(QDropEvent *) override;

private:
    // context: where the default key works, and a saved key that names no context
    QAction *add(const QString &id, const QString &text, const QKeySequence &key, QMenu *menu,
                 std::function<void()> fn, KeyContext context = KeyContext::Everywhere);
    // the menu bar: its menus one after another in the bar's order, each by its own builder
    // (mainwindow_menus.cpp and the files beside it), then laid out as Kainote has them
    struct Menus;
    void buildMenus();
    void buildFileMenu(Menus &menus);
    void buildEditMenu(Menus &menus);
    void buildVideoMenu(Menus &menus);
    void buildAudioMenu(Menus &menus);
    void buildViewMenu(Menus &menus);
    void buildSubtitlesMenu(Menus &menus);
    void buildAutomationCommands(); // the Automation menu and its fixed commands; the macros: buildAutomationMenu
    void buildHelpMenu();
    void layOutMenus(const Menus &menus);
    QMenu *barMenu(const QString &title); // a menu of the bar, its commands validated as it opens
    QMenu *subMenu(QMenu *parent, const QString &title);
    void addPanelKeys(QMenu *m, std::span<const PanelKey> keys, KeyContext context, const char *names,
                      const std::function<void(const char *)> &run);
    void buildToolbar();
    void buildStatusBar();
    void buildAutomationMenu();
    // the autoload scripts loaded in the background (Kainote), and loaded (or waited for) now
    void startAutoload();
    void ensureAutoload();
    void watchScripts();
    // a command's keys: those everywhere are the action's shortcuts, those of a panel in m_panelKeys
    QList<KeyBinding> bindings(const QAction *a) const;
    void setBindings(QAction *a, const QList<KeyBinding> &keys);
    void storeBindings(QAction *a, const QList<KeyBinding> &keys); // set, and saved in the settings
    void loadBindings(QAction *a); // the saved ones, else the default
    QString keysText(const QAction *a) const; // "Ctrl+D, Audio: K"
    void showHotkey(QAction *a) const; // the command's keys in its tooltip
    void assignHotkey(QAction *a);
    bool setHotkey(QPointer<QAction> a, const QList<KeyBinding> &keys);
    void editHotkeys();
    bool closeTab(int index);
    bool busy() const; // under a dialog or a running script, which hold rows of the tab as it is
    TabPanel *panel(int index) const;
    int indexOfPanel(TabPanel *t) const;
    void setSplit(TabPanel *second);
    void compareTabs(bool on);
    void followActive();
    // the tabs' files (a script, else its video) and the index of the front one among them
    QStringList sessionFiles(int *front) const;
    void openSession(const QStringList &files, int front);
    void openSessionFile(const QString &path); // saved by "Save session to file"
    bool saveAs(TabPanel *tab);
    bool saveTab(TabPanel *tab);
    void checkDisk(TabPanel *t); // offers to read a file another program changed again
    void convert(const QString &format);
    bool ebuSettings(fsb::ExportSpec &spec); // Aegisub's "Export to EBU STL format"; false: cancelled
    void runMacro(size_t id);
    void runScript(fsb::ScriptJob &job); // on a worker, with the progress window
    void automationManager();
    void correctErrors();
    void removeTemporary();
    void cleanAutosaves(); // at start
    void updateActions();
    void withRow(const std::function<void(TabPanel *, fsb::Row &)> &fn);

    QTabWidget *m_tabs;
    // Kainote "show two tabs": the second tab's panel lives in m_right instead of its tab slot
    QSplitter *m_split = nullptr;
    QWidget *m_right = nullptr;
    QPointer<TabPanel> m_second, m_prev;
    bool m_compareOn = false;
    bool m_medusa = false; // the audio's timing keys work anywhere in the window (Aegisub's Medusa mode)
    class QTimer *m_compareLater = nullptr; // edits rerun the comparison once typing pauses
    QToolBar *m_toolbar = nullptr;
    QMenu *m_automationMenu = nullptr;
    QFileSystemWatcher *m_scriptWatch = nullptr;
    QMap<QString, QAction *> m_actions;
    struct PanelBinding : KeyBinding {
        QPointer<QAction> action; // a script read again takes its macros' actions away
    };
    std::vector<PanelBinding> m_panelKeys; // the keys bound in a panel only
    bool m_openingPairs = false; // openFiles pairs the files itself: no same-named file offered
    int m_scriptsRunning = 0;    // runScript calls under way
    QSet<QString> m_autosaving;  // the files workers are writing
    bool m_diskRetry = false;    // checkDisk waits for a dialog or a script to end
    QMap<QString, QMenu *> m_recent;
    QLabel *m_statusFields[9];
    FindDialog *m_find = nullptr;
    QPointer<StyleManager> m_styles; // open beside the editor (Kainote), gone when closed
    std::optional<rust::Box<fsb::Automation>> m_automation;
    GuiAutomationHost *m_host = nullptr; // owned by m_automation
    std::optional<rust::Box<fsb::AutoloadJob>> m_autoloadJob;
    bool m_autoloaded = false;
    qint64 m_lastMacro = -1; // first macro of the last script loaded by hand
    bool m_checkingDisk = false;
};
