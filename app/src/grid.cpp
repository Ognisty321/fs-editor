#include "grid.h"

#include "audiobox.h"
#include "editbox.h"
#include "mainwindow_p.h"
#include "tabpanel.h"
#include "theme.h"
#include "videobox.h"

#include <QApplication>
#include <QClipboard>
#include <QContextMenuEvent>
#include <QInputDialog>
#include <QMenu>
#include <QPainter>
#include <QScopedValueRollback>
#include <string_view>
#include <QScrollBar>
#include <QSettings>
#include <numeric>

namespace {
// the theme's grid colours, read once per paint
struct GridTheme {
    QColor background = theme::color(theme::GridBackground), dialogue = theme::color(theme::GridDialogue),
           comment = theme::color(theme::GridComment), selection = theme::color(theme::GridSelection),
           onVideo = theme::color(theme::GridOnVideo), collision = theme::color(theme::GridCollision),
           compare = theme::color(theme::GridCompare), compareText = theme::color(theme::GridCompareText),
           text = theme::color(theme::GridText), lines = theme::color(theme::GridLines),
           header = theme::color(theme::GridHeader), headerText = theme::color(theme::GridHeaderText),
           labelNormal = theme::color(theme::GridLabelNormal), labelModified = theme::color(theme::GridLabelModified),
           labelSaved = theme::color(theme::GridLabelSaved), labelDoubtful = theme::color(theme::GridLabelDoubtful),
           active = theme::color(theme::GridActive), error = theme::color(theme::GridError);
};
constexpr int Pad = 4;

// Calls draw(x, width) for each (start, length) span of the raw text as the cell shows it: with
// tags hidden (mode 2) or simplified to the mark (mode 1)
template <class F>
void eachSpan(const std::vector<size_t> &spans, const QString &raw, const QString &shown, int mode, int markSize,
              const QRect &rect, const QFontMetrics &fm, F draw) {
    const auto shownAt = [&](size_t at) {
        int out = 0;
        bool block = false;
        for (size_t k = 0; k < at && k < size_t(raw.size()); ++k) {
            if (block) block = raw[k] != '}';
            else if (mode && raw[k] == '{') {
                block = true;
                out += mode == 1 ? markSize : 0;
            } else {
                ++out;
            }
        }
        return out;
    };
    for (size_t k = 0; k + 1 < spans.size(); k += 2) {
        const int s = shownAt(spans[k]), e = shownAt(spans[k] + spans[k + 1]);
        if (s >= shown.size()) break;
        draw(rect.left() + fm.horizontalAdvance(shown.left(s)), fm.horizontalAdvance(shown.mid(s, e - s)));
    }
}
} // namespace

Grid::Grid(TabPanel *tab) : QAbstractScrollArea(tab), m_tab(tab) {
    applySettings();
    viewport()->setMouseTracking(true);
    connect(&m_edgeTimer, &QTimer::timeout, this, [this] {
        if (m_selectTo < 0) return m_edgeTimer.stop();
        QMouseEvent e(QEvent::MouseMove, m_edgePos, viewport()->mapToGlobal(m_edgePos), Qt::NoButton, Qt::LeftButton,
                      Qt::NoModifier);
        mouseMoveEvent(&e);
    });
    QSettings st;
    setFont(st.value("grid/font", QFont("Tahoma", 10)).value<QFont>());
    for (const auto &v : st.value("grid/hiddenColumns").toList()) m_userHidden.insert(v.toInt());
    m_tagMode = st.value("grid/tagMode").toInt();
    // the last filter's options, as Kainote keeps them (the TL-only ones stay per tab)
    for (const QString &x : st.value("grid/filterStyles").toStringList()) filterSpec.hide_styles.push_back(fs::rs(x));
    filterSpec.hide_comments = st.value("grid/filterComments").toBool();
    filterSpec.invert = st.value("grid/filterInvert").toBool();
}

void Grid::resetFilter() {
    m_hiddenIds.clear();
    m_expanded.clear();
    m_keptHidden.clear();
    m_left = 0;
    filterOn = QSettings().value("grid/filterAfterLoad").toBool() &&
               (!filterSpec.hide_styles.empty() || filterSpec.hide_comments);
    applyFilter();
}

QString Grid::colName(int c) {
    static const char *names[] = {"#", QT_TR_NOOP("L."), QT_TR_NOOP("Start"), QT_TR_NOOP("End"), QT_TR_NOOP("Style"),
        QT_TR_NOOP("Actor"), QT_TR_NOOP("Left"), QT_TR_NOOP("Right"), QT_TR_NOOP("Vert."), QT_TR_NOOP("Effect"),
        QT_TR_NOOP("CPS"), QT_TR_NOOP("Wraps"), QT_TR_NOOP("Original text"), QT_TR_NOOP("Text")};
    return tr(names[c]);
}

int Grid::rowHeight() const { return fontMetrics().height() + 4; }

void Grid::setColumnHidden(int c, bool hidden) {
    if (hidden) m_userHidden.insert(c); else m_userHidden.erase(c);
    QVariantList l;
    for (int x : m_userHidden) l << x;
    QSettings().setValue("grid/hiddenColumns", l);
    layoutColumns();
    viewport()->update();
}

void Grid::applySettings() {
    QSettings st;
    // off, a click selects without taking the keys from the edit box; Tab still reaches the grid
    setFocusPolicy(st.value("grid/focusOnClick", true).toBool() ? Qt::StrongFocus : Qt::TabFocus);
    m_tagMark = st.value("grid/tagMark", QString(QChar(0x2600))).toString();
    m_centerActive = st.value("grid/centerActive", false).toBool();
    viewport()->update();
}

Grid::IgnoreFiltering::operator bool() const { return QSettings().value("grid/ignoreFiltering").toBool(); }

Grid::IgnoreFiltering &Grid::IgnoreFiltering::operator=(bool on) {
    QSettings().setValue("grid/ignoreFiltering", on);
    return *this;
}

int Grid::rowFrom(int row, int steps) const {
    const auto at = std::ranges::lower_bound(m_vis, size_t(std::max(0, row)));
    // from a hidden row the first step ends on the nearest shown one
    const bool between = at == m_vis.end() || *at != size_t(std::max(0, row));
    const auto to = (at - m_vis.begin()) + steps - (between && steps > 0 ? 1 : 0);
    return to >= 0 && to < std::ssize(m_vis) ? int(m_vis[size_t(to)]) : -1;
}

void Grid::clearMarker() {
    if (m_marker < 0) return;
    m_marker = -1;
    viewport()->update();
}

void Grid::setTagMode(int mode) {
    m_tagMode = mode;
    viewport()->update();
}

void Grid::refresh() {
    auto &s = m_tab->s();
    if (s.generation() != m_gen) {
        m_gen = s.generation();
        m_colInfo = s.column_info();
        if (s.row_count() != m_rowCount) m_expanded.clear();
        m_rowCount = s.row_count();
        applyFilter();
        layoutColumns();
        // the rows on the frame moved, or their times did
        m_onVideo.clear();
        if (m_videoMs >= 0)
            for (size_t r : s.rows_at(m_videoMs)) m_onVideo.insert(r);
    }
    m_collisions.clear();
    if (m_tab->active() >= 0)
        for (size_t r : s.overlapping(size_t(m_tab->active()))) m_collisions.insert(r);
    updateScroll();
    viewport()->update();
}

const fsb::ColumnInfo &Grid::columnInfo() {
    if (m_tab->s().generation() != m_gen) refresh();
    return m_colInfo;
}

void Grid::applyFilter() {
    m_vis.clear();
    if (filterOn) {
        auto &s = m_tab->s();
        filterSpec.hide_rows = s.rows_of_ids({m_hiddenIds.data(), m_hiddenIds.size()});
        m_vis = fs::vec(s.filter(filterSpec));
        if (!m_keptHidden.empty()) {
            const auto kept = fs::vec(s.rows_of_ids({m_keptHidden.data(), m_keptHidden.size()}));
            std::vector<size_t> shown;
            std::ranges::set_difference(m_vis, kept, std::back_inserter(shown));
            m_vis = std::move(shown);
        }
        if (!m_expanded.empty()) {
            std::vector<size_t> all;
            std::ranges::set_union(m_vis, m_expanded, std::back_inserter(all));
            m_vis = std::move(all);
        }
    } else {
        m_expanded.clear();
        m_vis.resize(m_tab->s().row_count());
        std::iota(m_vis.begin(), m_vis.end(), size_t(0));
    }
    m_folded = fs::vec(m_tab->s().tree_hidden());
    if (!m_folded.empty()) {
        std::vector<size_t> shown;
        std::ranges::set_difference(m_vis, m_folded, std::back_inserter(shown));
        m_vis = std::move(shown);
    }
    updateScroll();
    viewport()->update();
}

void Grid::filterNow() {
    m_keptHidden.clear();
    if (filterOn && QSettings().value("grid/filterKeep").toBool()) {
        std::vector<size_t> all(m_tab->s().row_count()), shown, hidden;
        std::iota(all.begin(), all.end(), size_t(0));
        std::ranges::set_union(m_vis, m_folded, std::back_inserter(shown)); // folded is not filtered
        std::ranges::set_difference(all, shown, std::back_inserter(hidden));
        const auto ids = m_tab->s().row_ids(fs::slice(hidden));
        m_keptHidden.assign(ids.begin(), ids.end());
    }
    filterOn = true;
    m_expanded.clear();
    applyFilter();
    QStringList styles;
    for (const auto &x : filterSpec.hide_styles) styles << fs::q(x);
    QSettings st;
    st.setValue("grid/filterStyles", styles);
    st.setValue("grid/filterComments", filterSpec.hide_comments);
    st.setValue("grid/filterInvert", filterSpec.invert);
}

void Grid::filterOff() {
    filterOn = false;
    m_hiddenIds.clear(); // the options stay for the next filter (Kainote)
    m_keptHidden.clear();
    applyFilter();
}

void Grid::hideSelected() {
    const auto sel = m_tab->selection();
    if (sel.empty()) return;
    const auto ids = m_tab->s().row_ids(fs::slice(sel));
    m_hiddenIds.assign(ids.begin(), ids.end());
    filterNow();
}

void Grid::makeTree() {
    const auto sel = m_tab->selection();
    if (sel.empty()) return;
    bool ok = false;
    const QString d = QInputDialog::getText(this, tr("Make tree"), tr("Description:"), QLineEdit::Normal, {}, &ok);
    if (!ok) return;
    const auto heads = fs::vec(m_tab->s().make_tree(fs::slice(sel), fs::Utf8(d)));
    m_tab->changed();
    if (!heads.empty()) m_tab->setActive(int(heads.front()));
}

void Grid::setCompare(std::map<size_t, std::vector<size_t>> rows) {
    m_compare = std::move(rows);
    viewport()->update();
}

void Grid::setLinked(std::set<size_t> rows) {
    m_linked = std::move(rows);
    viewport()->update();
}

void Grid::setVideoTime(qint64 ms) {
    if (ms == m_videoMs) return;
    m_videoMs = ms;
    m_onVideo.clear();
    if (ms >= 0)
        for (size_t r : m_tab->s().rows_at(ms)) m_onVideo.insert(r);
    viewport()->update();
}

void Grid::layoutColumns() {
    const auto info = m_tab->s().file_info();
    const QString fmt = fs::q(info.format);
    const bool ass = fmt == "ASS" || fmt == "SSA";
    const QFontMetrics fm(font());
    m_cols.clear();
    m_widths.clear();
    auto add = [&](int c, int w) {
        if (c != Num && c != Text && c != Original && m_userHidden.contains(c)) return;
        m_cols.push_back(c);
        m_widths.push_back(w);
    };
    const int timeW = fm.horizontalAdvance(QString(std::max(1, int(m_colInfo.hour_len)), '0') + ":00:00.00") + 2 * Pad;
    add(Num, fm.horizontalAdvance(QString::number(m_tab->s().row_count() + 1)) + 3 * Pad + 4);
    if (fmt == "TMP") {
        add(Start, timeW);
        add(Wraps, fm.horizontalAdvance("00/00/00") + 2 * Pad);
    } else if (!ass) {
        add(Start, timeW);
        add(End, timeW);
        add(Cps, fm.horizontalAdvance("CPS") + 3 * Pad);
        add(Wraps, fm.horizontalAdvance("00/00/00") + 2 * Pad);
    } else {
        const auto &ci = m_colInfo;
        auto maxw = [&](const rust::Vec<rust::String> &values, int cap) {
            int w = 40;
            for (const auto &v : values) w = std::max(w, fm.horizontalAdvance(fs::q(v)));
            return std::min(w, cap) + 2 * Pad;
        };
        if (ci.layer_len) add(Layer, fm.horizontalAdvance(QString(std::max(2, int(ci.layer_len)), '0')) + 3 * Pad);
        add(Start, timeW);
        add(End, timeW);
        add(Style, maxw(ci.styles, 160));
        if (!ci.actors.empty()) add(Actor, maxw(ci.actors, 140));
        if (ci.any_margin_l) add(MarginL, fm.horizontalAdvance("0000") + 2 * Pad);
        if (ci.any_margin_r) add(MarginR, fm.horizontalAdvance("0000") + 2 * Pad);
        if (ci.any_margin_v) add(MarginV, fm.horizontalAdvance("0000") + 2 * Pad);
        if (!ci.effects.empty()) add(Effect, maxw(ci.effects, 120));
        add(Cps, fm.horizontalAdvance("CPS") + 3 * Pad);
        add(Wraps, fm.horizontalAdvance("00/00/00") + 2 * Pad);
    }
    const int used = std::accumulate(m_widths.begin(), m_widths.end(), 0);
    const int rest = std::max(100, viewport()->width() - used);
    if (info.tl_mode) {
        add(Original, rest / 2);
        add(Text, rest - rest / 2 + m_left);
    } else {
        add(Text, rest + m_left); // scrolled sideways, it still ends at the grid's edge
    }
}

void Grid::setLeft(int x) {
    int most = 0;
    if (x > 0 && !m_widths.empty()) {
        // the text column without its share of the scroll, against the longest text on show
        const int room = m_widths.back() - m_left - 2 * Pad;
        const QFontMetrics fm(font());
        const int first = verticalScrollBar()->value(), rows = viewport()->height() / rowHeight();
        for (int vi = first; vi < std::min(first + rows, int(m_vis.size())); ++vi)
            most = std::max(most, fm.horizontalAdvance(cell(m_tab->s().row(m_vis[vi]), Text, m_vis[vi])) - room);
    }
    x = std::clamp(x, 0, most > 0 ? most + 2 * Pad : 0);
    if (x == m_left) return;
    m_left = x;
    layoutColumns();
    viewport()->update();
}

void Grid::resizeEvent(QResizeEvent *e) {
    QAbstractScrollArea::resizeEvent(e);
    layoutColumns();
    updateScroll();
    setLeft(m_left); // a wider grid may need less of it
}

void Grid::updateScroll() {
    const int page = std::max(1, viewport()->height() / rowHeight() - 1);
    verticalScrollBar()->setPageStep(page);
    verticalScrollBar()->setRange(0, std::max(0, int(m_vis.size()) - page));
}

int Grid::rowAt(int y) const {
    if (y < rowHeight()) return -1;
    const int vi = verticalScrollBar()->value() + (y - rowHeight()) / rowHeight();
    return vi < int(m_vis.size()) ? vi : -1;
}

int Grid::colAt(int x) const {
    int left = -m_left;
    for (size_t k = 0; k < m_cols.size(); ++k) {
        if (x < left + m_widths[k]) return m_cols[k];
        left += m_widths[k];
    }
    return -1;
}

QString Grid::cell(const fsb::Row &r, int col, size_t index) const {
    // Aegisub's text column: tag blocks simplified to ☀ or hidden, and at most 512 characters kept, so a long
    // drawing is not converted and shaped in full on every paint
    auto text = [&](const rust::String &t) {
        constexpr qsizetype Cap = 512;
        const std::string_view v(t.data(), t.size());
        QString s;
        for (size_t at = 0; at < v.size() && s.size() <= Cap;) {
            const size_t end = std::min(m_tagMode ? v.find('{', at) : v.npos, v.size());
            s += QString::fromUtf8(v.data() + at, qsizetype(std::min<size_t>(end - at, 4 * Cap)));
            if (end == v.size()) break;
            if (m_tagMode == 1) s += m_tagMark;
            const size_t close = v.find('}', end);
            at = close == v.npos ? v.size() : close + 1;
        }
        if (s.size() > Cap) s = s.left(Cap) + QChar(0x2026);
        return s;
    };
    const auto frames = [this] { return m_tab->edit() && m_tab->edit()->framesMode() && m_tab->video()->hasTimes(); };
    switch (col) {
    case Num: return QString::number(index + 1);
    case Layer: return QString::number(r.layer);
    case Start: return frames() ? QString::number(m_tab->video()->frameAtStart(r.start)) : fs::fmtTime(r.start);
    case End: return frames() ? QString::number(m_tab->video()->frameAtEnd(r.end)) : fs::fmtTime(r.end);
    case Style: return fs::q(r.style);
    case Actor: return fs::q(r.actor);
    case MarginL: return QString::number(r.margin_l);
    case MarginR: return QString::number(r.margin_r);
    case MarginV: return QString::number(r.margin_v);
    case Effect: return fs::q(r.effect);
    case Cps: return QString::number(int(r.cps + 0.5));
    case Wraps: return fs::q(r.wraps);
    case Original: return text(r.original);
    case Text: return text(r.text);
    }
    return {};
}

// Kainote's spell check in the grid: the text column's misspelled words get a red line. Words come
// from the full line (a drawing after \p1 is no words), mapped onto the shown text, whose tag blocks
// may be a ☀ or gone.
void Grid::underlineMisspelled(QPainter &p, const fsb::Row &r, const QString &shown, const QRect &rect) {
    auto *sp = spell::get();
    if (!sp) return;
    if (m_spellGen != spell::generation()) {
        m_misspelled.clear();
        m_spellGen = spell::generation();
    }
    const QString raw = fs::q(r.text);
    auto it = m_misspelled.constFind(raw);
    if (it == m_misspelled.cend()) {
        if (m_misspelled.size() > 20000) m_misspelled.clear();
        it = m_misspelled.insert(raw, fs::vec(sp->misspelled(r.text)));
    }
    if (it->empty()) return;
    const QFontMetrics fm = p.fontMetrics();
    p.save();
    p.setPen(QPen(theme::color(theme::GridMisspelled), 1));
    p.setClipRect(rect);
    const int y = rect.center().y() + (fm.ascent() - fm.descent()) / 2 + 2; // under the baseline
    eachSpan(*it, raw, shown, m_tagMode, int(m_tagMark.size()), rect, fm, [&](int x, int w) { p.drawLine(x, y, x + w, y); });
    p.restore();
}

void Grid::drawCell(QPainter &p, const QRect &rect, const QString &text) {
    if (text.isEmpty() || rect.width() <= 0) return;
    const CellKey key{text, rect.width()};
    QStaticText *laid = m_cellTexts.object(key);
    if (!laid) {
        const auto lay = [&p](const QString &s) {
            auto *st = new QStaticText(s);
            st->setTextFormat(Qt::PlainText);
            st->setPerformanceHint(QStaticText::AggressiveCaching);
            st->prepare(p.transform(), p.font());
            return st;
        };
        laid = lay(text);
        if (laid->size().width() > rect.width()) { // measured by the layout itself: most cells fit
            delete laid;
            laid = lay(p.fontMetrics().elidedText(text, Qt::ElideRight, rect.width()));
        }
        m_cellTexts.insert(key, laid); // the cache's now; not dropped at once, one cell costs 1 of 8192
    }
    p.drawStaticText(rect.left(), rect.top() + (rect.height() - p.fontMetrics().height()) / 2, *laid);
}

void Grid::paintEvent(QPaintEvent *) {
    QPainter p(viewport());
    const GridTheme T;
    const int rh = rowHeight(), w = viewport()->width();
    p.fillRect(viewport()->rect(), T.background);
    p.setFont(font());
    if (m_cellFont != font()) { // another font (the settings, the screen's scale): laid out again
        m_cellFont = font();
        m_cellTexts.clear();
    }
    // the style names, read again only after an edit: a repaint follows every scroll step
    if (m_styleGen != m_tab->s().generation()) {
        m_styleGen = m_tab->s().generation();
        m_styleNames.clear();
        for (const auto &st : m_tab->s().styles()) m_styleNames.insert(fs::q(st.name));
    }
    const QSet<QString> &styleNames = m_styleNames;

    // header
    p.fillRect(0, 0, w, rh, T.header);
    int x = -m_left;
    for (size_t k = 0; k < m_cols.size(); ++k) {
        p.setPen(T.headerText);
        drawCell(p, QRect(x + Pad, 0, m_widths[k] - 2 * Pad, rh), colName(m_cols[k]));
        p.setPen(T.lines);
        p.drawLine(x + m_widths[k] - 1, 0, x + m_widths[k] - 1, rh);
        x += m_widths[k];
    }

    const int first = verticalScrollBar()->value();
    for (int vi = first, y = rh; vi < int(m_vis.size()) && y < viewport()->height(); ++vi, y += rh) {
        const size_t i = m_vis[vi];
        const fsb::Row r = m_tab->s().row(i);
        p.fillRect(0, y, w, rh, r.comment ? T.comment : T.dialogue);
        if (m_onVideo.contains(i)) p.fillRect(0, y, w, rh, T.onVideo);
        const auto cmp = m_compare.find(i);
        if (cmp != m_compare.end()) p.fillRect(0, y, w, rh, T.compare);
        // a gap in the visible rows marks a filtered block, "+" to expand; "-" folds it again
        const char *fold = !filterOn ? nullptr : gapBefore(vi) ? "+" : expandedStart(i) ? "-" : nullptr;
        const QString marks = fs::q(r.markers);
        const bool selected = m_tab->isSelected(i);
        x = -m_left;
        for (size_t k = 0; k < m_cols.size(); ++k) {
            const int c = m_cols[k];
            const QRect cr(x, y, m_widths[k], rh);
            if (c != Num && marks.contains("[tree_description]")) {
                // Kainote: a tree's description fills the row behind the arrow that folds it
                const QRect rest = QRect(x, y, w - x, rh).adjusted(Pad, 0, -Pad, 0);
                const bool closed = std::ranges::binary_search(m_folded, i + 1);
                p.fillRect(QRect(x, y, w - x, rh), T.comment);
                if (selected) p.fillRect(QRect(x, y, w - x, rh), T.selection);
                p.setPen(T.text);
                drawCell(p, rest, QString(closed ? "▶  " : "▼  ") + fs::q(r.text));
                break;
            }
            if (c == Num) {
                QColor lc = r.doubtful ? T.labelDoubtful
                          : r.state == 1 ? T.labelModified
                          : r.state == 2 ? T.labelSaved
                                         : T.labelNormal;
                p.fillRect(cr, lc);
                if (fold) {
                    p.fillRect(cr.left(), cr.top() + 2, 8, 8, T.text);
                    p.setPen(T.background);
                    p.drawText(QRect(cr.left(), cr.top() + 2, 8, 8), Qt::AlignCenter, fold);
                }
                if (int(i) == m_marker) p.fillRect(cr.right() - 4, cr.top(), 4, rh, T.collision);
            } else if (const double red = c == Cps ? limits::cpsRed(int(r.cps + 0.5)) : 0; red > 0) {
                QColor e = T.error;
                e.setAlphaF(e.alphaF() * red);
                p.fillRect(cr, e);
            } else if ((c == Style && !styleNames.isEmpty() && !styleNames.contains(fs::q(r.style))) ||
                       (c == Wraps && limits::wrapsOver(fs::q(r.wraps)))) {
                p.fillRect(cr, T.error);
            }
            // under the text, not over it; the number keeps its state's colour whole (Aegisub)
            if (selected && c != Num) p.fillRect(cr, T.selection);
            const bool collide = (c == Text || c == Original) && m_collisions.contains(i);
            p.setPen(collide ? T.collision : T.text);
            const QString shown = cell(r, c, i);
            if (c == Text && cmp != m_compare.end()) {
                const QRect tx = cr.adjusted(Pad, 0, -Pad, 0);
                p.save();
                p.setClipRect(tx);
                eachSpan(cmp->second, fs::q(r.text), shown, m_tagMode, int(m_tagMark.size()), tx, p.fontMetrics(),
                         [&](int x, int w) { p.fillRect(x, cr.top() + 2, std::max(w, 2), rh - 4, T.compareText); });
                p.restore();
            }
            drawCell(p, cr.adjusted(Pad, 0, -Pad, 0), shown);
            if (c == Text) underlineMisspelled(p, r, shown, cr.adjusted(Pad, 0, -Pad, 0));
            p.setPen(T.lines);
            p.drawLine(cr.right(), cr.top(), cr.right(), cr.bottom());
            x += m_widths[k];
        }
        p.setPen(T.lines);
        p.drawLine(0, y + rh - 1, w, y + rh - 1);
        if (marks.contains("[tree_opened]") && !m_widths.empty()) { // an open tree's lines, framed
            p.setPen(T.text);
            p.drawLine(m_widths[0] - m_left, y, m_widths[0] - m_left, y + rh - 1);
            p.drawLine(w - 1, y, w - 1, y + rh - 1);
        }
        if (m_linked.contains(i)) p.fillRect(0, y + 1, 3, rh - 2, T.active);

        if (int(i) == m_tab->active()) {
            p.setPen(QPen(T.active, 2));
            p.drawRect(QRect(1 - m_left, y + 1, m_widths.empty() ? 0 : m_widths[0] - 2, rh - 2));
        }
    }

    // a window with nothing opened yet says how to begin
    if (untouched(m_tab) && !m_tab->video()->hasVideo()) {
        const QString key = m_tab->main()->action("openSubs")->shortcut().toString(QKeySequence::NativeText);
        const int top = rh * (int(m_vis.size()) + 1);
        p.setPen(T.headerText);
        p.drawText(QRect(0, top, w, viewport()->height() - top).adjusted(Pad, 0, -Pad, 0),
                   Qt::AlignCenter | Qt::TextWordWrap,
                   key.isEmpty() ? tr("Drop subtitles or a video here")
                                 : tr("Drop subtitles or a video here, or press %1").arg(key));
    }
}

void Grid::setAnchor(size_t row) {
    m_anchor = int(std::lower_bound(m_vis.begin(), m_vis.end(), row) - m_vis.begin());
}

void Grid::ensureVisible(int row) {
    auto it = std::find(m_vis.begin(), m_vis.end(), size_t(row));
    if (it == m_vis.end()) return;
    const int vi = int(it - m_vis.begin());
    auto *sb = verticalScrollBar();
    // Kainote's centred active line, for the jumps the grid's own clicks and keys did not make
    if (m_centerActive && !m_byHand) return sb->setValue(vi - sb->pageStep() / 2);
    if (vi < sb->value()) sb->setValue(vi);
    else if (vi >= sb->value() + sb->pageStep()) sb->setValue(vi - sb->pageStep() + 1);
}

void Grid::clickRow(int vi, Qt::KeyboardModifiers mods) {
    const size_t row = m_vis[vi];
    if (mods & Qt::ShiftModifier) {
        // the anchor is a place among the shown rows, fewer now maybe (deleted, filtered out)
        const int anchor = std::clamp(m_anchor, 0, int(m_vis.size()) - 1);
        const int a = std::min(anchor, vi), b = std::max(anchor, vi);
        // with Ctrl the range adds to the selection (Aegisub)
        std::vector<size_t> rows = mods & Qt::ControlModifier ? m_tab->selection() : std::vector<size_t>{};
        for (int k = a; k <= b; ++k) rows.push_back(m_vis[k]);
        m_tab->setSelection(rows, int(row));
        return;
    }
    m_anchor = vi;
    if (mods & Qt::ControlModifier) {
        m_tab->toggleSelected(row);
        // Kainote's "Change active line after add to selection"
        if (QSettings().value("grid/ctrlClickActive", true).toBool()) m_tab->setActive(int(row), false);
    } else {
        m_tab->setActive(int(row));
    }
}

// With Ctrl a second before the time, to see what leads up to it (Kainote)
void Grid::seekLine(qint64 ms, Qt::KeyboardModifiers mods) {
    m_tab->seekVideo(std::max<qint64>(0, mods & Qt::ControlModifier ? ms - 1000 : ms));
}

void Grid::mousePressEvent(QMouseEvent *e) {
    const QScopedValueRollback byHand(m_byHand, true);
    if (focusPolicy() & Qt::ClickFocus) setFocus();
    const int vi = rowAt(int(e->position().y()));
    const int col = colAt(int(e->position().x()));
    // Kainote: the header dragged scrolls the grid sideways
    if (e->button() == Qt::LeftButton && e->position().y() < rowHeight()) m_headerDrag = int(e->position().x()) + m_left;
    if (vi < 0) return;
    const size_t row = m_vis[vi];
    if (e->button() == Qt::LeftButton && e->modifiers() == Qt::NoModifier && isTreeHead(row))
        return toggleTree(row); // Kainote: a click on the description opens or closes the tree
    if (e->button() == Qt::LeftButton) {
        if (col == Num && e->position().x() + m_left < 10 && filterOn && (gapBefore(vi) || expandedStart(row))) {
            if (gapBefore(vi))
                for (size_t r = vi > 0 ? m_vis[vi - 1] + 1 : 0; r < row; ++r) m_expanded.insert(r);
            else
                for (size_t r = row; m_expanded.erase(r); ++r) {}
            applyFilter();
            return;
        }
        if ((e->modifiers() & Qt::AltModifier) && m_tab->isSelected(row)) {
            m_dragFrom = vi;
            return;
        }
        clickRow(vi, e->modifiers());
        if (!(e->modifiers() & Qt::ControlModifier)) m_selectTo = vi;
        const auto r = m_tab->s().row(row);
        if (col == Num) seekLine(e->modifiers() & Qt::ShiftModifier ? r.end : r.start, e->modifiers());
        else if (col == Start || col == End) m_tab->seekVideo(col == Start ? r.start : r.end);
    } else if (e->button() == Qt::MiddleButton) {
        if (e->modifiers() & Qt::ControlModifier) m_tab->setActive(int(row), false);
        else m_tab->playLine(int(row));
    } else if (e->button() == Qt::RightButton && col == Num) {
        m_marker = int(row); // sync marker for Shift Times "by video/audio"
        viewport()->update();
    }
}

void Grid::mouseMoveEvent(QMouseEvent *e) {
    const QScopedValueRollback byHand(m_byHand, true);
    if (m_headerDrag >= 0 && (e->buttons() & Qt::LeftButton)) return setLeft(m_headerDrag - int(e->position().x()));
    if (m_selectTo >= 0 && (e->buttons() & Qt::LeftButton)) {
        // a drag selects the lines it passes, the grid scrolling on past its edges (Aegisub), on a
        // timer while the mouse stays there, faster the farther it is
        auto *sb = verticalScrollBar();
        const int y = int(e->position().y());
        const int past = y < rowHeight() ? y - rowHeight() : std::max(0, y - viewport()->height() + 1);
        if (past) sb->setValue(sb->value() + (past < 0 ? -1 : 1) * (1 + std::abs(past) / rowHeight()));
        m_edgePos = e->position();
        if (!past) m_edgeTimer.stop();
        else if (!m_edgeTimer.isActive()) m_edgeTimer.start(50);
        int vi = rowAt(std::clamp(y, rowHeight(), viewport()->height() - 1));
        if (vi < 0) vi = int(m_vis.size()) - 1;
        if (vi >= 0 && vi != m_selectTo) {
            m_selectTo = vi;
            clickRow(vi, Qt::ShiftModifier);
        }
        return;
    }
    if (m_dragFrom < 0 || !(e->buttons() & Qt::LeftButton)) return;
    const int vi = rowAt(int(e->position().y()));
    if (vi < 0 || vi == m_dragFrom) return;
    moveShown(vi - m_dragFrom);
    m_dragFrom = vi;
}

void Grid::mouseReleaseEvent(QMouseEvent *) {
    m_dragFrom = m_selectTo = m_headerDrag = -1;
    m_edgeTimer.stop();
}

void Grid::mouseDoubleClickEvent(QMouseEvent *e) {
    const int vi = rowAt(int(e->position().y()));
    if (vi < 0) return;
    const size_t row = m_vis[vi];
    if (e->modifiers() == Qt::NoModifier && isTreeHead(row)) return; // its press toggled the tree
    const int col = colAt(int(e->position().x()));
    const auto r = m_tab->s().row(row);
    seekLine(col == End ? r.end : r.start, e->modifiers());
}

bool Grid::isTreeHead(size_t row) { return fs::q(m_tab->s().row(row).markers).contains("[tree_description]"); }

void Grid::toggleTree(size_t row) {
    m_tab->s().toggle_tree(row);
    m_tab->changed();
    // a line the tree folded away gives the active mark to the description (Kainote)
    if (const int a = m_tab->active(); a > int(row) && std::ranges::binary_search(m_folded, size_t(a)))
        m_tab->setActive(int(row));
}

// Kainote's menu on a tree's description line
void Grid::treeMenu(const QPoint &global, size_t row) {
    QMenu m(this);
    m.addAction(tr("Add lines"), this, [this, row] {
        const qint64 head = m_tab->s().tree_add_lines(row, fs::slice(m_tab->selection()));
        if (head < 0) return;
        m_tab->changed();
        m_tab->setActive(int(head));
    })->setEnabled(!m_tab->selection().empty());
    m.addAction(tr("Copy tree"), this, [this, row] {
        auto rows = fs::vec(m_tab->s().tree_members(row));
        rows.insert(rows.begin(), row);
        QApplication::clipboard()->setText(fs::q(m_tab->s().copy_rows(fs::slice(rows))));
    });
    m.addAction(tr("Change description"), this, [this, row] {
        auto r = m_tab->s().row(row);
        bool ok = false;
        const QString d = QInputDialog::getText(this, tr("Tree"), tr("Description:"), QLineEdit::Normal, fs::q(r.text), &ok);
        if (!ok) return;
        r.text = fs::rs(d);
        m_tab->s().set_row(row, r, "");
        m_tab->changed();
    });
    m.addAction(tr("Select tree lines"), this, [this, row] {
        const auto rows = fs::vec(m_tab->s().tree_members(row));
        if (rows.empty()) return;
        if (std::ranges::binary_search(m_folded, rows.front())) toggleTree(row); // shown to be selected
        m_tab->setSelection(rows, int(rows.front()));
    });
    m.addAction(tr("Remove tree"), this, [this, row] {
        m_tab->s().remove_tree(row);
        m_tab->changed();
    });
    m.exec(global);
}

void Grid::wheelEvent(QWheelEvent *e) {
    // Shift, or a wheel or touchpad that turns sideways: the columns, 10 pixels at a time
    const QPoint d = e->angleDelta();
    const bool shift = e->modifiers() & Qt::ShiftModifier;
    if (shift || std::abs(d.x()) > std::abs(d.y()))
        return setLeft(m_left - 10 * m_sideWheel.take(d.x() ? d.x() : d.y(), 20));
    verticalScrollBar()->setValue(verticalScrollBar()->value() - m_wheel.take(e->angleDelta().y(), 40)); // three rows a notch
}

void Grid::moveSelection(int delta) {
    selectMoved(fs::vec(m_tab->s().move_rows(fs::slice(m_tab->selection()), delta)));
}

void Grid::moveShown(int steps) {
    const auto sel = m_tab->selection();
    if (sel.empty() || !steps) return;
    // the shown row to end up beyond: the selected ones move with the block, so they are no steps
    qint64 to = -1;
    for (int left = std::abs(steps), row = int(sel.front()); left && (row = rowFrom(row, steps > 0 ? 1 : -1)) >= 0;)
        if (!std::ranges::binary_search(sel, size_t(row))) {
            to = row;
            --left;
        }
    if (to < 0) return;
    // where the block starts among the rows without it
    if (steps > 0) to += 1 - (std::ranges::upper_bound(sel, size_t(to)) - sel.begin());
    selectMoved(fs::vec(m_tab->s().move_rows(fs::slice(sel), to - qint64(sel.front()))));
}

void Grid::selectMoved(const std::vector<size_t> &moved) {
    m_tab->changed();
    if (!moved.empty()) {
        // the active line is where its place in the selection went (the rows close their gaps)
        const auto sel = m_tab->selection();
        const auto at = std::ranges::find(sel, size_t(std::max(0, m_tab->active()))) - sel.begin();
        m_tab->setSelection(moved, int(moved[size_t(at) < moved.size() ? size_t(at) : 0]));
    }
}

void Grid::keyPressEvent(QKeyEvent *e) {
    const auto *main = m_tab->main();
    if (main->runHotkey(e, KeyContext::Grid)) return;
    const QScopedValueRollback byHand(m_byHand, true);
    if (m_vis.empty()) return;
    auto pos = std::find(m_vis.begin(), m_vis.end(), size_t(std::max(0, m_tab->active())));
    int vi = pos == m_vis.end() ? 0 : int(pos - m_vis.begin());
    const int page = verticalScrollBar()->pageStep();
    int to = vi;
    switch (e->key()) {
    case Qt::Key_Up: to = vi - 1; break;
    case Qt::Key_Down: to = vi + 1; break;
    case Qt::Key_PageUp: to = vi - page; break;
    case Qt::Key_PageDown: to = vi + page; break;
    case Qt::Key_Home: to = 0; break;
    case Qt::Key_End: to = int(m_vis.size()) - 1; break;
    case Qt::Key_Return:
    case Qt::Key_Enter: m_tab->edit()->focusText(); return;
    default:
        if (e->matches(QKeySequence::SelectAll)) {
            selectAllShown();
            return;
        }
        if (e->matches(QKeySequence::Copy)) return copy();
        if (e->matches(QKeySequence::Cut)) return cut();
        if (e->matches(QKeySequence::Paste)) return paste();
        // the audio's keys that neither the grid nor the window has a use for work here too, as Aegisub's do
        m_byHand = false; // a jump like the audio's own
        if (main->runHotkey(e, KeyContext::Everywhere)) return;
        if (m_tab->audio()->hasAudio() &&
            main->runHotkey(e, KeyContext::Audio, [this](const QString &id) { m_tab->audio()->runCommand(id); }))
            return;
        QAbstractScrollArea::keyPressEvent(e);
        return;
    }
    to = std::clamp(to, 0, int(m_vis.size()) - 1);
    if (e->modifiers() & Qt::ShiftModifier) clickRow(to, Qt::ShiftModifier);
    else {
        m_anchor = to;
        m_tab->setActive(int(m_vis[to]));
    }
    ensureVisible(int(m_vis[to]));
}

// ---- actions ---------------------------------------------------------------

void Grid::copy() {
    QApplication::clipboard()->setText(fs::q(m_tab->s().copy_rows(fs::slice(m_tab->selection()))));
}

void Grid::cut() {
    copy();
    deleteRows();
}

void Grid::paste() {
    const QString text = QApplication::clipboard()->text();
    if (text.isEmpty()) return;
    // before the active line, as Aegisub and Kainote paste
    const int at = std::max(0, m_tab->active());
    const auto rows = fs::vec(m_tab->s().paste_rows(size_t(at), fs::Utf8(text)));
    m_tab->changed();
    if (!rows.empty()) m_tab->setSelection(rows, int(rows.front()));
}

void Grid::duplicate() {
    const auto rows = fs::vec(m_tab->s().duplicate_rows(fs::slice(m_tab->selection())));
    m_tab->changed();
    if (rows.empty()) return;
    if (!QSettings().value("grid/duplicateKeepsSelection", false).toBool())
        return m_tab->setSelection(rows, int(rows.front()));
    // Kainote's option: the originals stay selected; each run of copies follows its block of originals
    std::vector<size_t> originals;
    for (size_t i = 0, j; i < rows.size(); i = j + 1) {
        for (j = i; j + 1 < rows.size() && rows[j + 1] == rows[j] + 1;) ++j;
        for (size_t k = 0; k <= j - i; ++k) originals.push_back(rows[i] - (j - i + 1) + k);
    }
    m_tab->setSelection(originals, int(originals.front()));
}

void Grid::deleteRows() {
    auto sel = m_tab->selection();
    std::erase_if(sel, [this](size_t r) { return !shown(r); }); // what the filter hides is not deleted unseen
    if (sel.empty()) return;
    m_tab->s().delete_rows(fs::slice(sel));
    m_tab->changed();
    // the line now in its place, or the nearest one shown
    int row = std::min<int>(int(sel.front()), int(m_tab->s().row_count()) - 1);
    if (!shown(size_t(row)))
        for (const int step : {1, -1})
            if (const int next = rowFrom(row, step); next >= 0) {
                row = next;
                break;
            }
    m_tab->setActive(row);
}

void Grid::deleteText() {
    m_tab->s().clear_text(fs::slice(m_tab->selection()));
    m_tab->changed();
}

// timeMode: 0 from neighbours, 1 video time, 2 video frame
void Grid::insertRow(bool after, int timeMode) {
    auto &s = m_tab->s();
    const int act = m_tab->active();
    // Aegisub's Timing/Default Duration
    const qint64 dur = QSettings().value("subs/defaultDuration", 3000).toLongLong();
    const qint64 start = timeMode ? m_tab->videoStartTime() : 0;
    const qint64 end = timeMode == 2 ? m_tab->videoEndTime() : start + dur;
    size_t row;
    if (act < 0 || s.row_count() == 0) {
        row = s.insert_row(0, start, end);
    } else if (timeMode) {
        row = s.insert_beside(size_t(act), after, start, end, false);
    } else {
        // next to the line, in the time the others leave free (Aegisub)
        const fsb::Row r = s.row(size_t(act));
        row = after ? s.insert_beside(size_t(act), true, r.end, r.end + dur, true)
                    : s.insert_beside(size_t(act), false, r.start - dur, r.start, true);
    }
    m_tab->changed();
    m_tab->setActive(int(row));
}

void Grid::swapRows() {
    const auto sel = m_tab->selection();
    if (sel.size() != 2) return m_tab->main()->status(tr("Select two lines to swap them"));
    m_tab->s().swap_rows(sel[0], sel[1]);
    m_tab->changed();
}

// mode: 0 the texts joined, 1 the first kept, 2 the last kept, 3 as karaoke
void Grid::joinRows(int mode) {
    const auto sel = m_tab->selection();
    if (sel.size() < 2) return m_tab->main()->status(tr("Select at least two lines to join them"));
    const auto r = m_tab->s().join_rows(fs::slice(sel), uint8_t(mode));
    m_tab->changed();
    if (r >= 0) m_tab->setActive(int(r));
}

void Grid::makeContinuous(bool next) {
    m_tab->s().make_continuous(fs::slice(m_tab->selection()), next);
    m_tab->changed();
}

void Grid::selectNear(qint64 ms) {
    if (const qint64 row = m_tab->s().row_near(ms); row >= 0) m_tab->setActive(int(row), true, false);
}

void Grid::selectAllShown() {
    if (!m_vis.empty()) m_tab->setSelection(m_vis, m_tab->active());
}

void Grid::selectVisibleOnVideo() {
    const auto rows = fs::vec(m_tab->s().rows_at(m_tab->videoTime()));
    if (!rows.empty()) m_tab->setSelection(rows, int(rows.front()));
}

// how: 0 before the video frame, 1 into frames, 2 characters, 3 words, 4 wraps, 5 after the frame
void Grid::splitRows(int how) {
    auto &s = m_tab->s();
    const bool tl = s.file_info().tl_mode;
    // every line's parts, split in one go
    std::vector<size_t> rows, counts;
    QStringList all;
    std::vector<std::int64_t> starts, ends;
    for (const size_t row : m_tab->selection()) {
        const fsb::Row r = s.row(row);
        QStringList parts;
        std::vector<std::int64_t> st, en;
        // what the row shows: an untranslated row's original in translator mode
        const rust::String &shown = tl && !r.translated ? r.original : r.text;
        const QString text = fs::q(shown);
        if (how == 0 || how == 5) {
            // Aegisub's: the first part ends before (on) the frame shown, the second starts on (after)
            // it; a line not on the frame gets a copy on just that frame
            const qint64 a = m_tab->videoStartTime(), b = m_tab->videoEndTime(), t = how == 0 ? a : b;
            parts = {text, text};
            if (b <= r.start || a >= r.end) {
                st = {r.start, a};
                en = {r.end, b};
            } else if (t <= r.start || t >= r.end) {
                continue;
            } else {
                st = {r.start, t};
                en = {t, r.end};
            }
        } else if (how == 1) {
            auto *v = m_tab->video();
            if (!v->hasVideo()) return;
            // one line per frame the line is on, cut halfway between frames (Aegisub's START/END); a
            // \move becomes the \pos it is at on each frame (Kainote)
            std::vector<std::int64_t> at;
            for (qint64 f = v->frameAtStart(r.start), last = v->frameAtEnd(r.end); f <= last; ++f) {
                at.push_back(v->timeAt(f));
                st.push_back(std::max<std::int64_t>(r.start, v->timeAtStart(f)));
                en.push_back(std::min<std::int64_t>(r.end, v->timeAtEnd(f)));
            }
            for (const auto &t : s.frame_texts(row, shown, {at.data(), at.size()})) parts << fs::q(t);
        } else {
            // Kainote's: each character, word or wrap a line of the same times, placed where it was
            for (const auto &t : s.split_positioned(row, shown, uint8_t(how))) {
                parts << fs::q(t);
                st.push_back(r.start);
                en.push_back(r.end);
            }
        }
        if (parts.size() < 2) continue;
        rows.push_back(row);
        counts.push_back(size_t(parts.size()));
        all << parts;
        starts.insert(starts.end(), st.begin(), st.end());
        ends.insert(ends.end(), en.begin(), en.end());
    }
    if (rows.empty()) return;
    const auto texts = fs::rvec(all);
    const auto made = fs::vec(s.explode_rows(fs::slice(rows), fs::slice(counts), {texts.data(), texts.size()},
                                             {starts.data(), starts.size()},
                                             {ends.data(), ends.size()}));
    m_tab->changed();
    if (!made.empty()) {
        m_tab->setSelection(made, int(made.front()));
    }
}

void Grid::contextMenuEvent(QContextMenuEvent *e) {
    if (const int vi = rowAt(e->pos().y()); e->reason() == QContextMenuEvent::Mouse && vi >= 0 && isTreeHead(m_vis[vi]))
        return treeMenu(e->globalPos(), m_vis[vi]);
    if (colAt(e->pos().x()) == Num && e->reason() == QContextMenuEvent::Mouse) return; // sync marker
    contextMenu(e->globalPos());
}

void Grid::contextMenu(const QPoint &global) {
    auto &s = m_tab->s();
    auto *mw = m_tab->main();
    const auto sel = m_tab->selection();
    const bool tl = s.file_info().tl_mode;
    QMenu m(this);
    // Aegisub's recombine and karaoke split need the lines' one shared text, which a pair lacks
    for (const char *id : {"recombine", "splitKaraoke"}) mw->action(id)->setEnabled(!tl);
    // the window's actions, so they take hotkeys (Aegisub, Kainote); the menu greys what the
    // selection cannot do, and they check it themselves when a hotkey runs them
    const bool canJoin = sel.size() >= 2, video = m_tab->video()->hasVideo();
    const std::pair<const char *, bool> state[] = {
        {"swapLines", sel.size() == 2}, {"joinLines", canJoin},   {"joinKeepFirst", canJoin},
        {"joinKeepLast", canJoin},      {"joinKaraoke", canJoin}, {"splitBefore", video},
        {"splitAfter", video},          {"splitFrames", video},   {"splitChars", true},
        {"splitWords", true},           {"splitWraps", true},     {"fpsFromVideo", sel.size() == 2 && video}};
    for (auto [id, on] : state) mw->action(id)->setEnabled(on);
    auto *ins = m.addMenu(tr("Insert lines"));
    for (const char *id : {"insertBefore", "insertAfter", "insertBeforeVideo", "insertAfterVideo", "insertBeforeFrame",
                           "insertAfterFrame"})
        ins->addAction(mw->action(id));
    for (const char *id : {"duplicate", "swapLines", "joinLines", "joinKeepFirst", "joinKeepLast", "joinKaraoke",
                           "recombine", "continuousPrev", "continuousNext"})
        m.addAction(mw->action(id));
    auto *split = m.addMenu(tr("Split lines"));
    for (const char *id : {"splitBefore", "splitAfter", "splitFrames", "splitChars", "splitWords", "splitWraps", "splitKaraoke"})
        split->addAction(mw->action(id));
    m.addAction(mw->action("selectOnVideo"));
    m.addSeparator();
    m.addAction(tr("Copy"), QKeySequence::Copy, this, [this] { copy(); });
    m.addAction(tr("Cut"), QKeySequence::Cut, this, [this] { cut(); });
    m.addAction(tr("Paste"), QKeySequence::Paste, this, [this] { paste(); });
    m.addAction(mw->action("copyColumns"));
    m.addAction(mw->action("pasteOver"));
    m.addSeparator();
    m.addMenu(mw->action("gridColumns")->menu());
    mw->action("makeTree")->setEnabled(true);
    m.addAction(mw->action("makeTree"));
    m.addAction(mw->action("hideSelected"));
    m.addMenu(mw->action("gridFiltering")->menu());
    mw->action("filterIgnoreInActions")->setChecked(ignoreFilterInActions);
    m.addAction(mw->action("filterIgnoreInActions"));
    m.addAction(mw->action("changeFps"));
    m.addAction(mw->action("fpsFromVideo"));
    if (const QString f = fs::q(s.file_info().format); f == "ASS" || f == "SSA") {
        m.addSeparator();
        m.addAction(mw->action("pasteTranslation"));
        m.addAction(mw->action("pasteTranslationFile"));
        if (tl) m.addAction(mw->action("translationMatching"));
    }
    m.addSeparator();
    m.addAction(mw->action("subsFromVideo"));
    m.addSeparator();
    m.addAction(mw->action("deleteText"));
    m.addAction(mw->action("deleteTextKeepTags"));
    m.addAction(mw->action("deleteLines"));
    m.exec(global);
    for (auto [id, on] : state) mw->action(id)->setEnabled(true);
}
