// Audio box (Kainote layout): waveform or spectrogram drawn on the GPU via
// QRhi, timing of the active line, karaoke syllables, the search bar, the
// zoom/volume sliders and the 23-button row.
#pragma once

#include <span>

#include "bridge.h"
#include "dialogutil.h"
#include "mainwindow.h"
#include "rhiquad.h"

#include <QLine>
#include <QList>
#include <QSettings>
#include <QTimer>
#include <QWidget>
#include <algorithm>
#include <atomic>
#include <memory>
#include <optional>
#include <unordered_set>
#include <vector>

class TabPanel;
class AudioBox;
class QScrollBar;
class QSlider;
class QToolButton;
class QTimer;

class AudioView : public RhiView {
    Q_OBJECT
public:
    explicit AudioView(AudioBox *box);
    void dataChanged() { m_dataDirty = true; m_overlayDirty = true; update(); }
    void overlayChanged() { m_overlayDirty = true; update(); }

protected:
    void initialize(QRhiCommandBuffer *cb) override;
    void render(QRhiCommandBuffer *cb) override;
    void releaseResources() override;
    void mousePressEvent(QMouseEvent *) override;
    void mouseMoveEvent(QMouseEvent *) override;
    void mouseReleaseEvent(QMouseEvent *) override;
    void wheelEvent(QWheelEvent *) override;
    void keyPressEvent(QKeyEvent *) override;
    void leaveEvent(QEvent *) override;
    void enterEvent(QEnterEvent *) override;

private:
    void paintOverlay(QPainter &p);
    void paintIndexing(QPainter &p);
    void paintDecoding(QPainter &p, int pct);
    void moveMarker(qint64 t);
    QFont labelFont() const;
    int karaH() const;
    AudioBox *m_box;
    RhiQuad m_wave, m_overlay;
    std::unique_ptr<QRhiTexture> m_data, m_overlayTex;
    bool m_dataDirty = true, m_overlayDirty = true, m_spectrumTex = false;
    QRhiResourceUpdateBatch *m_pendingInit = nullptr;
    // the inactive lines of one overlay, by column: kept between paints for their memory
    std::vector<int> m_cover;
    std::vector<quint8> m_edge;
    QList<QLine> m_lines;
    // drag: 0 none, 1 start, 2 end, 3 ruler scroll, 4 a new selection from the press, 5 the line
    // moved, 6 the video scrubbed, 10+k karaoke boundary k
    int m_drag = 0;
    bool m_dragAll = false; // the other selected lines' starts (ends) go where the marker held does
    std::pair<qint64, qint64> m_moveFrom; // the line's times at the press
    int m_pressMulti = 0;                 // and AudioBox::m_multi
    Qt::MouseButton m_button = Qt::NoButton;
    int m_pressX = 0;
    qint64 m_pressT = 0;
    qint64 m_pressLeft = 0;
    WheelNotches m_wheel;
    int m_hoverX = -1;
    // a drag held past an edge goes on scrolling with the mouse still (Aegisub)
    QTimer m_edgeTimer;
    QPointF m_edgePos;
    Qt::KeyboardModifiers m_edgeMods;
};

class AudioBox : public QWidget {
    Q_OBJECT
    friend class AudioView;
public:
    static std::span<const PanelKey> keys(); // the audio's own keys
    void runCommand(const QString &id);
    explicit AudioBox(TabPanel *tab);
    ~AudioBox() override;

    bool hasAudio() const { return m_audio.has_value(); }
    const fsb::Audio *source() const { return m_audio ? &**m_audio : nullptr; }
    // withVideo: a file with no audio is no error; track: that one of several, else the preferred or asked
    void open(const QString &path, bool withVideo = false, int track = -1);
    int track() const { return m_track; } // of the file open, -1 when it has one
    void openBlank(qint64 ms, bool noise = false);
    bool openDummy(const QString &spec); // false: not one of Aegisub's "dummy-audio:" names
    QString dummySpec() const { return m_dummySpec; } // empty unless a blank one is open
    void close();
    QString path() const { return m_path; }
    // the file open, or the one still being decoded that replaces it
    QString wanted() const { return m_opening.isEmpty() ? m_path : m_opening; }
    // a file being indexed: the panel is shown for it, empty, with how far the index got
    bool opening() const { return !m_opening.isEmpty(); }

    void play(qint64 from, qint64 to, bool withVideo = false); // without: the video stops (Aegisub)
    void setSpectrum(bool on);
    bool spectrum() const { return m_spectrum; } // the spectrum or the waveform, as its toggle sets it
    void stop();
    bool playing() const;
    qint64 positionMs() const;
    void setVolume(float v);
    int volume() const; // percent, of the slider
    void changeVolume(int v);
    qint64 markTime() const { return m_mark; }
    std::pair<qint64, qint64> selection() const { return {m_selStart, m_selEnd}; }
    void centerOn(qint64 ms);
    void setMark(qint64 ms);

    void lineChanged();   // active row changed
    void docChanged();    // document edited elsewhere
    void settingsChanged(); // the spectrum's options
    void videoMoved() { m_view->overlayChanged(); } // the video's position is drawn
    void commit();        // writes the markers (auto-commit too)
    // the commit command: then the next line, when asked; resetNext (Shift+G) always goes on, the
    // next line timed from this one's end for the default duration (Aegisub's audio/commit/default)
    void commitAndNext(bool resetNext = false, bool next = false); // next: whatever the toggle says

signals:
    void opened(); // the audio open changed, or a file began or stopped being indexed
    void volumeChanged(int percent);

protected:
    void keyPressEvent(QKeyEvent *) override;
    void showEvent(QShowEvent *) override;
    void hideEvent(QHideEvent *) override;

private:
    // coordinates
    double msPerPx() const { return m_msPerPx; }
    int xOf(qint64 ms) const { return int(std::clamp(double(ms - m_left) / m_msPerPx, -1e9, 1e9)); }
    qint64 msAt(int x) const { return m_left + qint64(x * m_msPerPx); }
    qint64 snap(qint64 ms, bool toggle) const;
    qint64 snapBy(std::initializer_list<qint64> times, bool toggle, bool moved = false) const;
    std::pair<qint64, qint64> playRange() const;
    qint64 markPlayMs() const;
    const std::vector<std::pair<qint64, qint64>> &inactiveLines() const;
    void setLeft(qint64 ms);
    void zoom(int steps, int aroundX); // in when positive
    void ensureVisible(qint64 a, qint64 b);
    void updateScroll();
    void setSelection(qint64 start, qint64 end, bool fromDrag);
    void reset(); // close() without telling anyone, for an open that follows at once
    void loaded();
    void pollLoading();
    // how far the file is read, in percent, -1 once it is: its index while it opens (indexing),
    // then its decoding behind the waveform
    int loadingPct(bool &indexing) const;
    void showProgress(); // drawn on the panel, or in the status bar while a view hides the panel
    void tick();
    void playSelection();
    bool stepLine(int dir, bool playIt = true); // false at the first or last line
    void stepSyllable(int dir);
    void modifyStart(int steps);
    void modifyLength(int steps, bool shiftFollowing);
    bool followLine();
    QString autoSplitText(const QString &text, qint64 duration) const;
    void writeProposedSplit();
    void karaokeChanged();
    QWidget *buttonRow();

    TabPanel *m_tab;
    std::optional<rust::Box<fsb::Audio>> m_audio;
    QString m_path, m_dummySpec;
    QString m_opening; // being loaded
    int m_openPct = 0; // of its index
    // the progress last drawn, and whether the status bar tells it
    int m_shownPct = -1;
    bool m_shownIndexing = false, m_progressInStatus = false;
    int m_track = -1;
    // set to stop a file still being indexed (close, a newer open, destruction)
    std::shared_ptr<std::atomic_bool> m_openCancel = std::make_shared<std::atomic_bool>(false);
    qint64 m_duration = 0;
    // how much of it is decoded, from its start: the audio is there at once and fills in (Aegisub's RAM cache)
    qint64 m_loadedMs = 0;
    qint64 m_left = 0;
    double m_msPerPx = 10;
    float m_vzoom = 1;
    qint64 m_selStart = 0, m_selEnd = 0;
    bool m_selModified = false;
    qint64 m_mark = -1;
    qint64 m_playEnd = -1;
    int m_dragId = 0;
    // other lines' starts and ends on the marker a Ctrl+drag took along (Aegisub), and which marker
    std::vector<size_t> m_linkStarts, m_linkEnds;
    int m_linkMarker = 0;
    qint64 m_linkAt = 0; // where that marker is now
    int m_multi = 0; // what the other selected lines take on the commit: 1 the start, 2 the end, 4 the move
    qint64 m_multiStart = 0, m_multiEnd = 0, m_multiBy = 0; // and those
    std::vector<fsb::Syllable> m_syl;
    int m_activeSyl = 0;
    QString m_autoText; // the automatic split shown, not written until edited or committed
    mutable std::vector<std::pair<qint64, qint64>> m_inactive;
    mutable std::vector<size_t> m_inactiveRows; // the row of each
    mutable std::tuple<quint64, int, int> m_inactiveKey{~quint64(0), -1, -1};
    // read on every overlay repaint and snap; values set anywhere in the app show here at once
    QSettings m_settings;

    AudioView *m_view;
    QScrollBar *m_scroll;
    QSlider *m_hzoom, *m_vzoomSlider, *m_volume;
    QToolButton *m_link, *m_spectrumToggle;
    QTimer *m_timer;
    QTimer *m_loadTimer; // while the audio is decoded
    // toggles
    bool m_karaoke = false, m_autoSplit = false, m_autoCommit = true, m_nextOnCommit = false, m_autoScroll = true,
         m_spectrum = false, m_enhance = false;
};
