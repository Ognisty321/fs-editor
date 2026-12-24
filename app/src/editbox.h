// The edit box (Kainote layout): tag bar, info row, TL original editor,
// text editor with tag highlighting and the fields row. Edits are applied
// live; consecutive edits of one field merge into one undo step.
#pragma once

#include "bridge.h"
#include "dialogutil.h"
#include "mainwindow.h"

#include <QElapsedTimer>
#include <QLineEdit>
#include <QPlainTextEdit>
#include <QSyntaxHighlighter>
#include <QWidget>

#include <functional>
#include <memory>
#include <optional>
#include <unordered_map>
#include <vector>

class TabPanel;
class QAbstractButton;
class QCheckBox;
class QComboBox;
class QLabel;
class QMenu;
class QSpinBox;
class QRadioButton;
class QToolButton;
class QHBoxLayout;
class QCompleter;

// Start/End/Duration field: h:mm:ss.cc in overwrite mode, or a frame number.
// Hunspell spell checking shared by every text box (settings spell/enabled, spell/dir, spell/lang).
namespace spell {
fsb::Speller *get(); // nullptr when disabled or no dictionary could be loaded
void reload();       // after a settings change: reload the dictionary, re-highlight
QString dir();
QString defaultDir(); // next to the program
QStringList languages(const QString &in = {}); // of the dictionaries in a folder: the one set, unless given
// "polski (pl_PL)", the code as data
void fillLanguages(QComboBox *box, const QString &current, const QString &in = {});
void addWord(const QString &word); // to the user dictionary of the loaded language
void removeWord(const QString &word);
void removeWords(const QStringList &words); // several at once (Kainote), one reload
QStringList userWords();
int generation();                  // changes on every reload, for caches of results
} // namespace spell

// Character counter limits from Settings (subs/maxCps, subs/maxLineLength, subs/maxLines), and what
// characters per second counts (subs/cpsIgnore*, applied by reload()).
namespace limits {
int cps();
double cpsRed(int cps); // 0..1: how red a cell with these characters per second is
bool wrapsOver(const QString &wraps); // "a/b/c" line lengths: too many lines or one too long
void reload();                        // after a settings change
} // namespace limits

class TimeEdit : public QLineEdit {
    Q_OBJECT
public:
    explicit TimeEdit(QWidget *parent = nullptr);
    void setFrames(bool on);
    bool frames() const { return m_frames; }
    void setMs(qint64 ms, qint64 frame);
    qint64 ms() const;      // -1 when invalid
    qint64 frame() const;
signals:
    void edited();
protected:
    void wheelEvent(QWheelEvent *) override;
    void keyPressEvent(QKeyEvent *) override;
    void contextMenuEvent(QContextMenuEvent *) override;
private:
    void showTime(const QString &time);
    bool pasteTime();
    qint64 unitAt(const QPoint &pos); // the ms of the part (hour, minute...) under the mouse
    void step(int n, qint64 unit);
    qint64 m_dragUnit = 10;
    bool m_frames = false;
    WheelNotches m_wheel;
};

class SubsTextEdit : public QPlainTextEdit {
    Q_OBJECT
public:
    explicit SubsTextEdit(QWidget *parent = nullptr);
    QString text() const; // toPlainText() would make ordinary spaces of the no-break ones
    void setText(const QString &t);
    // While the mouse drags a number of the text up or down: a number of that drag, else 0
    int numberDrag() const { return m_dragging ? m_dragId : 0; }
    // a karaoke template line: its !code! and $variables are highlighted (Aegisub)
    void setTemplateLine(bool on) {
        if (on != m_templateLine) m_templateLine = on, m_highlighter->rehighlight();
    }
signals:
    void keyCommand(const QString &id); // one of EditBox::keys()
    void splitRequested(qint64 atMs); // -1 estimate, -2 keep both times, else at that time
    void revertRequested();
    void insertOriginalRequested();
    void textSizeStepped(int n); // Ctrl+wheel
protected:
    void keyPressEvent(QKeyEvent *) override;
    void contextMenuEvent(QContextMenuEvent *) override;
    void mouseDoubleClickEvent(QMouseEvent *) override;
    void wheelEvent(QWheelEvent *) override;
    void focusOutEvent(QFocusEvent *) override;
private:
    bool addSpellActions(QMenu *m, QAction *first, const QTextCursor &at);
    bool numberAt(int at, int &start, int &end, double &step) const;
    int stepNumber(int start, int end, double by); // returns its new end
    void updateCalltip();
    void matchBraces();
    void markSameWord();
    QList<QTextEdit::ExtraSelection> m_braceMarks, m_sameWord; // shown together
    QString m_sameWordOf; // the double-clicked word m_sameWord marks
    QLabel *m_calltip = nullptr;
    QCompleter *m_completer;
    WheelNotches m_wheel;
    QSyntaxHighlighter *m_highlighter;
    bool m_templateLine = false;
    int m_dragStart = 0, m_dragId = 0;
    double m_dragStep = 1;
    bool m_dragging = false;
};

// A selected line as a tag edit works on it: where the tag goes is the text box's cursor and
// selection for the active line, the start for the others.
struct TagLine {
    size_t row = 0;
    QString text;
    int from = 0, to = 0;
    std::shared_ptr<const fsb::StyleData> style; // of the name "" when the script lacks it
};

class EditBox : public QWidget {
    Q_OBJECT
public:
    explicit EditBox(TabPanel *tab);
    void load(int row);
    void reload();
    void focusText();
    void selectText(int from, int length, bool original = false); // UTF-16 positions in the line text
    std::pair<int, int> textSelection(bool original = false) const; // start, end
    QString selectedText(bool original = false) const;
    // The line text's cursor and selection for aegisub.gui: 1-based UTF-8 byte positions (Scintilla's)
    void scriptCursor(int64_t &cursor, int64_t &start, int64_t &end) const;
    void setScriptCursor(int64_t cursor, int64_t start, int64_t end);
    int row() const { return m_row; }
    bool framesMode() const { return m_framesMode; } // the grid shows frames too (Aegisub)
    static std::span<const PanelKey> keys(); // the text fields' own keys (Kainote's edit box hotkeys)
    void runCommand(const QString &id, SubsTextEdit *in = nullptr); // in: the text field; default the line's

protected:
    void resizeEvent(QResizeEvent *) override;
    void changeEvent(QEvent *) override;
    bool eventFilter(QObject *o, QEvent *e) override;

private:
    void commit(const char *field, bool everyLine = true); // everyLine: of the selection, not only the active one
    void showTimes(const fsb::Row &r, const QString &skip);
    void updateInfo(const fsb::Row &r);
    void rebuildTagButtons();
    void nextLine();
    /// `original`: at the cursor of the translator's original box.
    void splitAtCursor(qint64 atMs, bool original = false);
    void setColorTag(int which, bool sampler = false); // sampler: Kainote's colour sampler
    void toggleTag(const QString &name);
    std::vector<TagLine> tagLines(bool everyLine = true) const; // the active line first
    void writeTagLines(const std::vector<TagLine> &lines);      // merges within one m_undoStep
    void editTags(const std::function<void(TagLine &)> &edit, bool everyLine = true); // one undo step
    void setCursor(int from, int to);
    void setTextSize(double points);
    void configureTagButton(int index, bool added = false); // added: just now, so Cancel drops it
    void wrapFields();

    TabPanel *m_tab;
    int m_row = -1;
    std::optional<uint64_t> m_rowId; // of the line m_initial is the text of
    QString m_initial; // the text when the line became active (Aegisub's edit/revert)
    // the times of each selected line before the time fields changed them (Aegisub's initial_times)
    std::unordered_map<size_t, std::pair<qint64, qint64>> m_initialTimes;
    // a new undo step for typing after a cursor jump, a switch between typing and deleting or a
    // 30 s pause (Scintilla's and Aegisub's)
    int m_undoStep = 0, m_editKind = 0, m_editPos = -1;
    QElapsedTimer m_lastEdit;
    bool m_loading = false;
    bool m_framesMode = false;

    QHBoxLayout *m_tagBar, *m_userTags;
    QComboBox *m_an;
    QLabel *m_lineLabel, *m_wrapsLabel, *m_cpsLabel;
    QLabel *m_textInfo; // Length / Lines / Ln / Col / Sel / Ch under the text
    void updateTextInfo();
    QCheckBox *m_tlMode;
    QRadioButton *m_timeRadio, *m_frameRadio;
    QWidget *m_tlBox;
    SubsTextEdit *m_original, *m_text;
    // Aegisub's Show Original: the line's text when it became active, above the text, with its buttons
    QCheckBox *m_showInitial;
    QPlainTextEdit *m_initialView;
    QWidget *m_initialButtons;
    QCheckBox *m_hideOriginal, *m_doubtful, *m_movingTags;
    QAbstractButton *m_fontButton, *m_pasteAll, *m_pasteSelected; // their commands click them (Kainote)
    QCheckBox *m_comment;
    QSpinBox *m_layer, *m_ml, *m_mr, *m_mv;
    TimeEdit *m_start, *m_end, *m_duration;
    QComboBox *m_style, *m_actor, *m_effect;
    QToolButton *m_styleEdit;
    QWidget *m_fields1, *m_fields2;
    QHBoxLayout *m_row1, *m_row2;
    QList<QWidget *> m_wrapWidgets;
};
