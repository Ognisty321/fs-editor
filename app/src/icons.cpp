#include "icons.h"

#include "theme.h"

#include <QApplication>
#include <QFile>
#include <QHash>
#include <QIconEngine>
#include <QPainter>
#include <QPalette>
#include <QPixmap>
#include <QStyle>
#include <QStyleOption>
#include <QSvgRenderer>

namespace {
// Renders the SVG it is given (a toolbar icon in its colour, the program's icon as it is) at the
// size and scale asked for, once each: Qt's own SVG engine cannot recolour and is a plugin a
// package may lack, and pre-rendering six sizes of every icon slowed startup. A second SVG, when
// there is one, is the drawing for fewer than 32 pixels (as tools/appicon.py builds the .ico).
class SvgEngine final : public QIconEngine {
public:
    explicit SvgEngine(QByteArray svg, QByteArray small = {}) : m_svg(std::move(svg)), m_small(std::move(small)) {}
    SvgEngine(QByteArray svg, const QColor &color) : m_svg(std::move(svg)), m_color(color) {}
    QIconEngine *clone() const override { return new SvgEngine(*this); }
    QSize actualSize(const QSize &size, QIcon::Mode, QIcon::State) override { return size; }
    QPixmap pixmap(const QSize &size, QIcon::Mode mode, QIcon::State state) override {
        return scaledPixmap(size, mode, state, 1.0);
    }
    QPixmap scaledPixmap(const QSize &size, QIcon::Mode mode, QIcon::State, qreal scale) override {
        const QSize px = (QSizeF(size) * scale).toSize();
        const QColor ink = tint();
        const std::pair key(quint64(px.width()) << 32 | quint64(px.height()) << 8 | quint64(mode), ink.rgb());
        if (auto it = m_cache.constFind(key); it != m_cache.cend()) return *it;
        QPixmap pm(px);
        pm.fill(Qt::transparent);
        {
            QPainter p(&pm);
            QByteArray svg = !m_small.isEmpty() && px.width() < 32 ? m_small : m_svg;
            QSvgRenderer(svg.replace("currentColor", ink.name().toLatin1())).render(&p);
        }
        // the disabled/selected looks QIcon makes for added pixmaps
        if (mode == QIcon::Disabled || mode == QIcon::Selected) {
            QStyleOption opt;
            opt.palette = QApplication::palette();
            pm = QApplication::style()->generatedIconPixmap(mode, pm, &opt);
        }
        pm.setDevicePixelRatio(scale);
        m_cache.insert(key, pm);
        return pm;
    }
    void paint(QPainter *p, const QRect &rect, QIcon::Mode mode, QIcon::State state) override {
        p->drawPixmap(rect, scaledPixmap(rect.size(), mode, state, p->device()->devicePixelRatio()));
    }

private:
    // asked for at each paint, so the icons follow the theme: the colours are chosen for the dark
    // window, and stand out too little on a light one (under 3:1) unless darkened
    QColor tint() const {
        if (!m_color.isValid()) return QApplication::palette().color(QPalette::WindowText);
        return theme::darkWindow() ? m_color : m_color.darker(170);
    }
    QByteArray m_svg, m_small;
    QColor m_color;
    QHash<std::pair<quint64, QRgb>, QPixmap> m_cache;
};
} // namespace

QIcon icon(const QString &name, const QColor &color) {
    static QHash<QString, QIcon> cache;
    const QString key = name + (color.isValid() ? color.name() : QString());
    if (auto it = cache.constFind(key); it != cache.cend()) return *it;
    QFile f(":/icons/" + name + ".svg");
    if (!f.open(QIODevice::ReadOnly)) return {};
    const QIcon ic(new SvgEngine(f.readAll(), color));
    cache.insert(key, ic);
    return ic;
}

QIcon appIcon() {
    QFile f(":/appicon/fsed.svg"), small(":/appicon/fsed-small.svg");
    if (!f.open(QIODevice::ReadOnly)) return {};
    return QIcon(new SvgEngine(f.readAll(), small.open(QIODevice::ReadOnly) ? small.readAll() : QByteArray()));
}
