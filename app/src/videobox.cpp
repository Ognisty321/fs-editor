#include "videobox.h"

#include "audiobox.h"
#include "dialogutil.h"
#include "icons.h"
#include "editbox.h"
#include "grid.h"
#include "mainwindow_p.h"
#include "tabpanel.h"
#include "theme.h"
#include "visualtools.h"

#include <QApplication>
#include <QCheckBox>
#include <QClipboard>
#include <QCloseEvent>
#include <QComboBox>
#include <QContextMenuEvent>
#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QHBoxLayout>
#include <QInputDialog>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPainter>
#include <QPainterPath>
#include <QScreen>
#include <QSettings>
#include <QSlider>
#include <QSplitter>
#include <QStandardPaths>
#include <QTimer>
#include <QStyleOptionSlider>
#include <QToolButton>
#include <QToolTip>
#include <QVBoxLayout>
#include <QWheelEvent>

#include <climits>
#include <cmath>
#include <cstring>
#include <tuple>
#include <utility>

// ---- worker -------------------------------------------------------------------

namespace {
std::atomic<quint64> pictures{0}; // the serial of the last picture made

// The frame's picture as RGBA, without the subtitles; called with the media locked. Drawing on it
// detaches it from the cached one.
QImage decode(VideoMedia &m, qint64 frame) {
    if (m.video && frame == m.cachedFrame) return m.cached;
    if (!m.video) { // a dummy: one picture for every frame
        if (m.cached.isNull()) {
            m.cached = QImage(m.width, m.height, QImage::Format_RGBA8888);
            m.cached.fill(m.dummyColor);
            if (m.dummyPattern) { // Aegisub's: 8x8 squares, every other one lighter (darker for light colours)
                QColor other = m.dummyColor.toHsl();
                const int l = other.lightness();
                other.setHsl(other.hue(), other.saturation(), l + 24 <= 255 ? l + 24 : l - 24);
                QPainter p(&m.cached);
                for (int y = 0; y < m.height; y += 8)
                    for (int x = (y / 8) % 2 ? 0 : 8; x < m.width; x += 16) p.fillRect(x, y, 8, 8, other);
            }
        }
        return m.cached;
    }
    QImage img(m.width, m.height, QImage::Format_RGBA8888);
    (*m.video)->frame(frame, rust::Slice<uint8_t>(img.bits(), size_t(img.sizeInBytes())));
    m.cachedFrame = frame;
    m.cached = img;
    return img;
}

// Three buffers of these sizes for a frame's planes: a set of the pool that only the pool holds
// (the view shows a later frame, its graphics queue is done with it), else a new one.
std::array<QByteArray, 3> &planeBuffers(VideoMedia &m, qsizetype luma, qsizetype chroma) {
    const auto fits = [&](const std::array<QByteArray, 3> &s) {
        return s[0].size() == luma && s[1].size() == chroma && s[2].size() == chroma;
    };
    std::erase_if(m.planePool, [&](const auto &s) { return !fits(s); }); // another video's
    for (auto &s : m.planePool)
        if (s[0].isDetached() && s[1].isDetached() && s[2].isDetached()) return s;
    if (m.planePool.size() >= 4) m.planePool.erase(m.planePool.begin()); // all held: let the oldest go
    return m.planePool.emplace_back(std::array<QByteArray, 3>{QByteArray(luma, Qt::Uninitialized),
                                                              QByteArray(chroma, Qt::Uninitialized),
                                                              QByteArray(chroma, Qt::Uninitialized)});
}

// The frame's picture for the view, without the subtitles; called with the media locked.
VideoPicture picture(VideoMedia &m, qint64 frame) {
    if (!m.video) { // a dummy: one picture for every frame
        if (m.shownFrame != -2) {
            m.shown = {};
            m.shown.rgba = decode(m, frame);
            m.shown.serial = ++pictures;
            m.shownFrame = -2;
        }
        return m.shown;
    }
    // again when the view found that it cannot show samples of 16 bits, or was told not to show planes
    const bool usable = m.shown.y.isEmpty() || (m.planes && (m.deepPlanes || !m.shown.deep()));
    if (frame == m.shownFrame && usable) return m.shown;
    VideoPicture p;
    if (m.planes) {
        // as large as the last frame's, which only a video's first frame has to ask for
        const auto size = [](const fsb::FramePlanes &l) {
            return std::pair(qsizetype(l.width) * l.height * l.bytes, qsizetype(l.chroma_width) * l.chroma_height * l.bytes);
        };
        const auto slice = [](QByteArray &b) { return rust::Slice<uint8_t>(reinterpret_cast<uint8_t *>(b.data()), size_t(b.size())); };
        auto [luma, chroma] = size(m.shown.planes);
        for (int tries = 0; tries < 2; ++tries) {
            auto &b = planeBuffers(m, luma, chroma);
            p.planes = (*m.video)->frame_planes(frame, slice(b[0]), slice(b[1]), slice(b[2]));
            if (!p.planes.planar || (p.planes.bytes == 2 && !m.deepPlanes)) break;
            if (p.planes.copied) {
                p.y = b[0];
                p.u = b[1];
                p.v = b[2];
                break;
            }
            std::tie(luma, chroma) = size(p.planes);
        }
    }
    if (p.y.isEmpty()) p.rgba = decode(m, frame);
    p.serial = ++pictures;
    m.shownFrame = frame;
    m.shown = p;
    return p;
}

// The subtitles at `ms` for the view to lay over the frame's picture; called with the media locked
// and a renderer in it.
SubsPicture subtitles(VideoMedia &m, qint64 ms) {
    const size_t w = size_t(m.width), h = size_t(m.height);
    if (m.subsBufSize != w * h * 4) {
        m.subsBuf = std::make_unique_for_overwrite<uint8_t[]>(w * h * 4);
        m.subsBufSize = w * h * 4;
    }
    std::array<int32_t, 4> box{};
    const int found = (*m.renderer)->overlay_box(ms, w, h, w, h, rust::Slice<uint8_t>(m.subsBuf.get(), m.subsBufSize),
                                                 rust::Slice<int32_t>(box.data(), box.size()));
    if (found == 2) return m.subsShown; // libass drew what it drew for the frame before
    SubsPicture s;
    s.frame = QSize(m.width, m.height);
    if (found == 1) {
        QImage img(box[2] - box[0], box[3] - box[1], QImage::Format_RGBA8888_Premultiplied);
        std::memcpy(img.bits(), m.subsBuf.get(), size_t(img.sizeInBytes())); // four bytes a pixel: no padding in a row
        s.image = img;
        s.at = QPoint(box[0], box[1]);
        s.serial = ++pictures;
    }
    m.subsShown = s;
    return s;
}
} // namespace

void FrameWorker::render(quint64 id, qint64 frame, qint64 ms, bool subs) {
    if (id < latest.load()) return; // a newer request is queued
    std::lock_guard g(m_media->m);
    VideoPicture pic;
    SubsPicture over;
    try {
        pic = picture(*m_media, frame);
        if (subs && m_media->renderer) {
            if (auto s = m_media->takeSubs()) (*m_media->renderer)->load_subs(**s);
            over = subtitles(*m_media, ms);
        }
    } catch (const rust::Error &e) {
        emit failed(QString::fromUtf8(e.what()));
    }
    emit ready(id, frame, pic, over);
}

// ---- view ---------------------------------------------------------------------

VideoView::VideoView(VideoBox *box) : RhiView(box), m_box(box) {
    setMouseTracking(true);
    setFocusPolicy(Qt::ClickFocus);
    setMinimumSize(160, 90);
}

void VideoView::setFrame(const VideoPicture &picture, const SubsPicture &subs) {
    // the picture a tool's drag or a typed letter renders again is on the graphics card already
    m_frameDirty |= picture.serial != m_frame.serial;
    m_subsDirty |= subs.serial != m_subs.serial;
    m_frame = picture;
    m_subs = subs;
    // a picture of planes made before this view found that it has no textures for them
    if (!showable(m_frame)) QMetaObject::invokeMethod(m_box, [b = m_box] { b->request(); }, Qt::QueuedConnection);
    update();
}

QSize VideoBox::displaySize() const {
    const double par = m_info.sar_num > 0 && m_info.sar_den > 0 ? double(m_info.sar_num) / m_info.sar_den : 1.0;
    return {qRound(m_info.width * std::max(1.0, par)), qRound(m_info.height * std::max(1.0, 1 / par))};
}

QRectF VideoView::displayRect() const {
    const auto info = m_box->info();
    double vw = info.width > 0 ? info.width : 16, vh = info.height > 0 ? info.height : 9;
    if (info.sar_num > 0 && info.sar_den > 0) vw = vw * info.sar_num / info.sar_den;
    const double s = std::min(width() / vw, height() / vh) * m_shrink;
    return QRectF((width() - vw * s) / 2, (height() - vh * s) / 2, vw * s, vh * s);
}

QPointF VideoView::toWidget(QPointF p) const {
    const auto info = m_box->tab()->s().file_info();
    const QRectF d = displayRect();
    const double nx = p.x() / std::max(1, info.play_res_x), ny = p.y() / std::max(1, info.play_res_y);
    return {d.left() + (nx - m_zoom.left()) / m_zoom.width() * d.width(),
            d.top() + (ny - m_zoom.top()) / m_zoom.height() * d.height()};
}

QPointF VideoView::toScript(QPointF p) const {
    const auto info = m_box->tab()->s().file_info();
    const QRectF d = displayRect();
    const double nx = m_zoom.left() + (p.x() - d.left()) / d.width() * m_zoom.width();
    const double ny = m_zoom.top() + (p.y() - d.top()) / d.height() * m_zoom.height();
    return {nx * info.play_res_x, ny * info.play_res_y};
}

double VideoView::scriptScale() const {
    return displayRect().width() / m_zoom.width() / std::max(1, m_box->tab()->s().file_info().play_res_x);
}

void VideoView::setZoom(QRectF uv, double shrink) {
    m_zoom = uv.normalized().intersected(QRectF(0, 0, 1, 1));
    if (m_zoom.width() < 0.1 || m_zoom.height() < 0.1) m_zoom = {0, 0, 1, 1};
    m_shrink = m_zoom == QRectF(0, 0, 1, 1) ? std::clamp(shrink, 0.1, 1.0) : 1.0;
    m_box->tab()->main()->updateStatus();
    updateOverlay();
}

void VideoView::initialize(QRhiCommandBuffer *) {
    if (m_frameQuad.ready()) return;
    auto *u = rhi()->nextResourceUpdateBatch();
    // Textures for the quads to be made with, and nothing in them: each gets its picture, at the
    // picture's size, before it is first drawn. A picture put in here would wait in `u` for the
    // first render, which replaces the texture when a frame is there already, and be written to
    // a deleted one.
    const auto empty = [this](std::unique_ptr<QRhiTexture> &t, QRhiTexture::Format format) {
        t.reset(rhi()->newTexture(format, QSize(16, 16)));
        t->create();
    };
    for (auto *t : {&m_frameTex, &m_subsTex, &m_overlayTex}) empty(*t, QRhiTexture::RGBA8);
    for (auto &t : m_planeTex) empty(t, QRhiTexture::R8);
    const QString texture = ":/shaders/texture.frag.qsb";
    // into the frame's own texture, sample for sample
    auto *whole = m_whole.init(rhi(), QRhiTexture::RGBA8);
    m_rgbaQuad.init(rhi(), whole, 1, texture, false, false, m_frameTex.get(), u);
    m_subsQuad.init(rhi(), whole, 1, texture, true, false, m_subsTex.get(), u);
    // The chroma rows between the two steps keep more than a sample's bits, hence a texture of
    // floats; ten-bit video is planes of 16-bit samples. Without such textures the frames come as
    // RGBA.
    m_stages = rhi()->isTextureFormatSupported(QRhiTexture::RGBA16F, QRhiTexture::RenderTarget);
    m_deep = rhi()->isTextureFormatSupported(QRhiTexture::R16);
    if (m_stages) {
        m_rowsQuad.init(rhi(), m_rows.init(rhi(), QRhiTexture::RGBA16F), 1, ":/shaders/chroma.frag.qsb", false, false,
                        m_planeTex[1].get(), u, 2);
        m_planesQuad.init(rhi(), whole, 1, ":/shaders/yuv.frag.qsb", false, false, m_planeTex[0].get(), u, 2);
    } else {
        m_box->m_media->planes = false;
    }
    m_box->m_media->deepPlanes = m_deep;
    // onto the widget
    auto *rp = renderTarget()->renderPassDescriptor();
    m_frameQuad.init(rhi(), rp, sampleCount(), texture, false, true, m_whole.texture(), u);
    m_overlayQuad.init(rhi(), rp, sampleCount(), texture, true, false, m_overlayTex.get(), u);
    m_pendingInit = u;
    m_frameDirty = m_subsDirty = m_overlayDirty = true;
    if (!showable(m_frame)) QMetaObject::invokeMethod(m_box, [b = m_box] { b->request(); }, Qt::QueuedConnection);
}

void VideoView::render(QRhiCommandBuffer *cb) {
    auto *u = m_pendingInit ? m_pendingInit : rhi()->nextResourceUpdateBatch();
    m_pendingInit = nullptr;
    const QSize out = renderTarget()->pixelSize();
    const double dpr = devicePixelRatioF();
    const bool planes = !m_frame.y.isEmpty();
    const bool shown = !m_frame.isNull() && showable(m_frame);
    // The frame with its subtitles is put together in a texture of its own size, as it was on the
    // CPU before, and only when either is another one: its planes made RGB in two steps or its
    // RGBA as it came, then the subtitles over that.
    const bool compose = shown && (m_frameDirty || m_subsDirty);
    const bool rows = compose && planes && m_frameDirty;
    bool subs = false;
    if (compose) {
        const auto &l = m_frame.planes;
        const QSize size = planes ? QSize(l.width, l.height) : m_frame.rgba.size();
        m_whole.resize(size);
        if (rows) {
            const QSize chroma(l.chroma_width, l.chroma_height);
            uploadPlane(rhi(), m_planeTex[0], m_frame.y, size, l.bytes, u);
            uploadPlane(rhi(), m_planeTex[1], m_frame.u, chroma, l.bytes, u);
            uploadPlane(rhi(), m_planeTex[2], m_frame.v, chroma, l.bytes, u);
            m_rows.resize(QSize(l.width, l.chroma_height));
            RhiQuad::Uniforms cu; // what chroma.frag and yuv.frag make the RGB from
            const float p[] = {float(l.width),          float(l.height),         float(l.chroma_width),
                               float(l.chroma_height),  l.chroma_x,              l.chroma_y,
                               l.chroma_width < l.width ? 0.5f : 1.0f, l.chroma_height < l.height ? 0.5f : 1.0f};
            std::copy(p, p + 4, cu.p0);
            std::copy(p + 4, p + 8, cu.p1);
            std::copy(l.to_rgb.begin(), l.to_rgb.begin() + 4, cu.c0);
            std::copy(l.to_rgb.begin() + 4, l.to_rgb.begin() + 8, cu.c1);
            std::copy(l.to_rgb.begin() + 8, l.to_rgb.end(), cu.c2);
            cu.c3[0] = l.chroma_top;
            m_rowsQuad.setTextures({m_planeTex[1].get(), m_planeTex[2].get()});
            m_rowsQuad.setUniforms(u, cu, m_rows.whole(), m_rows.size());
            m_planesQuad.setTextures({m_planeTex[0].get(), m_rows.texture()});
            m_planesQuad.setUniforms(u, cu, m_whole.whole(), size);
        } else if (!planes) {
            if (m_frameDirty) uploadImage(rhi(), m_frameTex, m_frame.rgba, u);
            m_rgbaQuad.setTexture(m_frameTex.get());
            m_rgbaQuad.setUniforms(u, RhiQuad::Uniforms{}, m_whole.whole(), size);
        }
        if (!m_subs.image.isNull() && m_subs.frame == size) {
            if (m_subsDirty) uploadImage(rhi(), m_subsTex, m_subs.image, u);
            m_subsQuad.setTexture(m_subsTex.get());
            m_subsQuad.setUniforms(u, RhiQuad::Uniforms{}, m_whole.part(QRectF(m_subs.at, m_subs.image.size())), size);
            subs = true;
        }
        m_frameQuad.setTexture(m_whole.texture());
        m_frameDirty = m_subsDirty = false;
    }
    // after a resize the old overlay would be stretched over the new size
    if (m_overlayDirty || !m_overlayTex || m_overlayTex->pixelSize() != out) {
        QImage ov(out, QImage::Format_RGBA8888_Premultiplied);
        ov.fill(Qt::transparent);
        ov.setDevicePixelRatio(dpr);
        {
            QPainter p(&ov);
            p.setRenderHint(QPainter::Antialiasing);
            if (QSettings().value("video/overscan").toBool()) paintOverscan(p);
            if (m_zoomDragging) {
                p.setPen(QPen(Qt::yellow, 1, Qt::DashLine));
                p.drawRect(QRectF(m_zoomDragStart, mapFromGlobal(QCursor::pos()).toPointF()));
            }
            // Aegisub's Tool/Visual/Autohide: the tools only while the mouse is over the video
            if (!QSettings().value("video/autohideTools", false).toBool() || underMouse()) m_box->m_tools->paint(p);
        }
        if (uploadImage(rhi(), m_overlayTex, ov, u)) m_overlayQuad.setTexture(m_overlayTex.get());
        m_overlayDirty = false;
    }
    const QRectF d = displayRect();
    RhiQuad::Uniforms fu;
    fu.uvRect[0] = float(m_zoom.left());
    fu.uvRect[1] = float(m_zoom.top());
    fu.uvRect[2] = float(m_zoom.right());
    fu.uvRect[3] = float(m_zoom.bottom());
    m_frameQuad.setUniforms(u, fu, QRectF(d.topLeft() * dpr, d.size() * dpr), out);
    m_overlayQuad.setUniforms(u, RhiQuad::Uniforms{}, QRectF(QPointF(0, 0), QSizeF(out)), out);
    // every upload and number above goes with the first pass there is
    if (rows) {
        cb->beginPass(m_rows.target(), Qt::black, {1.0f, 0}, std::exchange(u, nullptr));
        m_rowsQuad.draw(cb, m_rows.size());
        cb->endPass();
    }
    if (compose) {
        cb->beginPass(m_whole.target(), Qt::black, {1.0f, 0}, std::exchange(u, nullptr));
        (planes ? m_planesQuad : m_rgbaQuad).draw(cb, m_whole.size());
        if (subs) m_subsQuad.draw(cb, m_whole.size());
        cb->endPass();
    }
    cb->beginPass(renderTarget(), QColor(0x10, 0x10, 0x10), {1.0f, 0}, u);
    if (shown) m_frameQuad.draw(cb, out);
    m_overlayQuad.draw(cb, out);
    cb->endPass();
}

// Aegisub's overscan mask (BBC guidelines): title safe and action safe areas, rounded corners.
void VideoView::paintOverscan(QPainter &p) const {
    const QRectF d = displayRect();
    const bool wide = d.width() / d.height() > 1.75;
    const QPointF areas[] = {wide ? QPointF(.1, .05) : QPointF(.067, .05), wide ? QPointF(.035, .035) : QPointF(.033, .035)};
    for (const QPointF a : areas) {
        const QPointF m(a.x() * d.width(), a.y() * d.height());
        const QPointF c[] = {d.topLeft() + m, QPointF(d.right() - m.x(), d.top() + m.y()), d.bottomRight() - m,
                             QPointF(d.left() + m.x(), d.bottom() - m.y())};
        QPainterPath inner;
        for (int i = 0; i < 4; ++i) {
            const QPointF prev = c[(i + 3) % 4], next = c[(i + 1) % 4];
            const QPointF from = (prev + c[i] * 4) / 5, to = (next + c[i] * 4) / 5;
            if (i == 0) inner.moveTo(from);
            else inner.lineTo(from);
            inner.quadTo(c[i], to);
        }
        inner.closeSubpath();
        QPainterPath mask;
        mask.addRect(d);
        p.fillPath(mask.subtracted(inner), QColor(30, 70, 200, 128));
    }
}

void VideoView::releaseResources() {
    m_rowsQuad.release();
    m_planesQuad.release();
    m_rgbaQuad.release();
    m_rows.release();
    m_whole.release();
    m_frameQuad.release();
    m_subsQuad.release();
    m_overlayQuad.release();
    for (auto &t : m_planeTex) t.reset();
    m_frameTex.reset();
    m_subsTex.reset();
    m_overlayTex.reset();
    if (m_pendingInit) m_pendingInit->release(); // never sent: its buffers are gone now
    m_pendingInit = nullptr;
}

void VideoView::mousePressEvent(QMouseEvent *e) {
    if (m_box->m_zoomMode && e->button() == Qt::LeftButton) {
        m_zoomDragging = true;
        m_zoomDragStart = e->position();
        return;
    }
    if (m_box->m_tools->tool() == VisualTools::Pointer && e->button() == Qt::LeftButton &&
        !(e->modifiers() & Qt::ControlModifier) && m_zoom != QRectF(0, 0, 1, 1)) {
        m_panning = true;
        m_panFrom = e->position();
        m_panZoom = m_zoom;
        setCursor(Qt::ClosedHandCursor);
        return;
    }
    if (m_box->m_tools->press(e)) updateOverlay();
}

void VideoView::mouseMoveEvent(QMouseEvent *e) {
    m_box->pointerMoved(e->globalPosition().toPoint());
    if (m_panning) {
        const QRectF d = displayRect();
        const QPointF by = e->position() - m_panFrom;
        QRectF z = m_panZoom.translated(-by.x() / d.width() * m_panZoom.width(), -by.y() / d.height() * m_panZoom.height());
        z.moveLeft(std::clamp(z.left(), 0.0, 1 - z.width()));
        z.moveTop(std::clamp(z.top(), 0.0, 1 - z.height()));
        m_zoom = z;
        updateOverlay(); // the frame and the handles with it
        return;
    }
    if (m_zoomDragging || m_box->m_tools->move(e)) updateOverlay();
}

void VideoView::leaveEvent(QEvent *) { updateOverlay(); } // the crosshair goes with the mouse

void VideoView::mouseReleaseEvent(QMouseEvent *e) {
    // Kainote's pause on a left click with the pointer (a click, not a pan of the zoomed video)
    if (e->button() == Qt::LeftButton && !(e->modifiers() & Qt::ControlModifier) && !m_zoomDragging &&
        m_box->m_tools->tool() == VisualTools::Pointer && m_box->playing() &&
        (!m_panning || (e->position() - m_panFrom).manhattanLength() < 3) &&
        QSettings().value("video/clickPauses", false).toBool())
        m_box->pause();
    if (m_panning) {
        m_panning = false;
        unsetCursor();
        return;
    }
    if (m_zoomDragging) {
        m_zoomDragging = false;
        m_box->m_zoomMode = false;
        const QRectF d = displayRect();
        auto uv = [&](QPointF p) {
            return QPointF(m_zoom.left() + (p.x() - d.left()) / d.width() * m_zoom.width(),
                           m_zoom.top() + (p.y() - d.top()) / d.height() * m_zoom.height());
        };
        setZoom(QRectF(uv(m_zoomDragStart), uv(e->position())));
        return;
    }
    if (m_box->m_tools->release(e)) updateOverlay();
}

void VideoView::mouseDoubleClickEvent(QMouseEvent *e) {
    // full screen is left (Kainote); else the cross puts the lines there (Aegisub), or with no line goes full screen
    const bool pointer = m_box->m_tools->tool() == VisualTools::Pointer && e->button() == Qt::LeftButton;
    if (pointer && m_box->isFullScreen()) return m_box->setFullscreen(false);
    if (m_box->m_tools->doubleClick(e)) return updateOverlay();
    if (m_box->m_tools->tool() == VisualTools::Pointer && e->button() == Qt::LeftButton)
        m_box->setFullscreen(!m_box->isFullScreen());
}

void VideoView::wheelEvent(QWheelEvent *e) {
    const auto mods = e->modifiers();
    if (!(mods & Qt::ControlModifier) && m_box->m_tools->wheel(e)) {
        updateOverlay();
        return;
    }
    // Aegisub's Video/Scroll Action, Ctrl and Shift Scroll Action: 0 resizes the box, 1 reversed,
    // 2 zooms, 3 reversed, 4 pans, 5 with X and Y swapped, 6 nothing
    QSettings st;
    const int action = mods & Qt::ControlModifier ? st.value("video/ctrlScrollAction", 0).toInt()
                       : mods & Qt::ShiftModifier ? st.value("video/shiftScrollAction", 4).toInt()
                                                  : st.value("video/scrollAction", 2).toInt();
    const QPoint d = e->angleDelta();
    const int dy = d.y() ? d.y() : d.x(); // Shift turns the wheel sideways on some systems
    switch (action) {
    case 0:
    case 1:
        if (const int by = m_wheel.take(dy, 4)) emit m_box->heightDelta(action ? -by : by);
        break;
    case 2:
    case 3:
        // 100%..1000% around the cursor
        if (const int n = m_wheel.take(dy)) zoomBy(std::pow(1.2, action == 3 ? n : -n), e->position());
        break;
    case 4:
    case 5: {
        // a notch moves a tenth of what is shown
        const QPointF step = action == 4 ? QPointF(d.x(), d.y()) : QPointF(d.y(), d.x());
        QRectF z = m_zoom.translated(-step.x() / 1200.0 * m_zoom.width(), -step.y() / 1200.0 * m_zoom.height());
        z.moveLeft(std::clamp(z.left(), 0.0, 1 - z.width()));
        z.moveTop(std::clamp(z.top(), 0.0, 1 - z.height()));
        if (z != m_zoom) setZoom(z);
        break;
    }
    default:
        break;
    }
}

void VideoView::zoomBy(double f, QPointF at) {
    // below the fitted size the whole frame shrinks about the view's centre (to 10%, as zooming in goes to 1000%)
    if (m_shrink < 1 || (f > 1 && m_zoom == QRectF(0, 0, 1, 1))) {
        const double s = m_shrink / f;
        if (s <= 1) return setZoom({0, 0, 1, 1}, s);
        f = 1 / s; // the rest of the step zooms in
        m_shrink = 1;
    }
    const QRectF d = displayRect();
    const QPointF c(m_zoom.left() + (at.x() - d.left()) / d.width() * m_zoom.width(),
                    m_zoom.top() + (at.y() - d.top()) / d.height() * m_zoom.height());
    const double nw = std::clamp(m_zoom.width() * f, 0.1, 1.0), nh = std::clamp(m_zoom.height() * f, 0.1, 1.0);
    QRectF z(c.x() - (c.x() - m_zoom.left()) * nw / m_zoom.width(), c.y() - (c.y() - m_zoom.top()) * nh / m_zoom.height(),
             nw, nh);
    z.moveLeft(std::clamp(z.left(), 0.0, 1 - nw));
    z.moveTop(std::clamp(z.top(), 0.0, 1 - nh));
    setZoom(z);
}

void VideoView::keyPressEvent(QKeyEvent *e) {
    if (m_box->m_tools->key(e)) {
        updateOverlay();
        return;
    }
    const auto *main = m_box->tab()->main();
    if (main->runHotkey(e, KeyContext::Video, [this](const QString &id) { m_box->runCommand(id); })) return;
    if (!(e->modifiers() & ~Qt::KeypadModifier))
        switch (e->key()) { // the frame steps are the window's Left/Right too
        case Qt::Key_Left: m_box->stepFrames(-1); return;
        case Qt::Key_Right: m_box->stepFrames(1); return;
        case Qt::Key_Escape: m_box->setFullscreen(false); return;
        }
    // a plain key the video has no use for, which it kept from the window's shortcuts
    if (main->runHotkey(e, KeyContext::Everywhere)) return;
    RhiView::keyPressEvent(e);
}

// Kainote's video hotkeys and defaults; Num , is Num . where the numpad types a decimal comma
static const PanelKey kVideoKeys[] = {
    {"videoPlay", QT_TRANSLATE_NOOP("VideoBox", "Play / Pause"), "Space"},
    {"video5Forward", QT_TRANSLATE_NOOP("VideoBox", "5 seconds forward"), "L"},
    {"video5Back", QT_TRANSLATE_NOOP("VideoBox", "5 seconds back"), ";"},
    {"videoMinuteForward", QT_TRANSLATE_NOOP("VideoBox", "A minute forward"), "Up"},
    {"videoMinuteBack", QT_TRANSLATE_NOOP("VideoBox", "A minute back"), "Down"},
    {"videoNextFile", QT_TRANSLATE_NOOP("VideoBox", "Next file"), "."},
    {"videoPrevFile", QT_TRANSLATE_NOOP("VideoBox", "Previous file"), ","},
    {"videoVolumeUp", QT_TRANSLATE_NOOP("VideoBox", "Volume up"), "Num+."},
    {"videoVolumeUpAlt", QT_TRANSLATE_NOOP("VideoBox", "Volume up (alternative)"), "Num+,"},
    {"videoVolumeDown", QT_TRANSLATE_NOOP("VideoBox", "Volume down"), "Num+0"},
    {"videoNextChapter", QT_TRANSLATE_NOOP("VideoBox", "Next chapter"), "M"},
    {"videoPrevChapter", QT_TRANSLATE_NOOP("VideoBox", "Previous chapter"), "N"},
    {"videoFullscreen", QT_TRANSLATE_NOOP("VideoBox", "Full screen on or off"), "F"},
    {"videoMinimize", QT_TRANSLATE_NOOP("VideoBox", "Leave full screen and minimize"), "B"},
    // Aegisub's "copy coordinates": the script point under the mouse
    {"videoCopyCoords", QT_TRANSLATE_NOOP("VideoBox", "Copy the coordinates under the mouse"), "Ctrl+C"},
    // Kainote's, of its context menu
    {"videoStop", QT_TRANSLATE_NOOP("VideoBox", "Stop"), ""},
    {"videoProgressBar", QT_TRANSLATE_NOOP("VideoBox", "Show / hide progress bar"), ""},
    {"videoAspect", QT_TRANSLATE_NOOP("VideoBox", "Change aspect ratio..."), ""},
    // Aegisub's video/aspect/*
    {"videoAspectDefault", QT_TRANSLATE_NOOP("VideoBox", "Aspect ratio: the video's own"), ""},
    {"videoAspectFull", QT_TRANSLATE_NOOP("VideoBox", "Aspect ratio: full screen (4:3)"), ""},
    {"videoAspectWide", QT_TRANSLATE_NOOP("VideoBox", "Aspect ratio: widescreen (16:9)"), ""},
    {"videoAspectCinematic", QT_TRANSLATE_NOOP("VideoBox", "Aspect ratio: cinematic (2.35)"), ""},
    {"videoRemove", QT_TRANSLATE_NOOP("VideoBox", "Remove video"), ""},
};

std::span<const PanelKey> VideoBox::keys() { return kVideoKeys; }

void VideoBox::runCommand(const QString &id) {
    if (id == "videoPlay") togglePlay();
    else if (id == "video5Forward") seekMs(time() + 5000);
    else if (id == "video5Back") seekMs(time() - 5000);
    else if (id == "videoMinuteForward") seekMs(time() + 60000);
    else if (id == "videoMinuteBack") seekMs(time() - 60000);
    else if (id == "videoNextFile") openSibling(1);
    else if (id == "videoPrevFile") openSibling(-1);
    else if (id == "videoVolumeUp" || id == "videoVolumeUpAlt") m_volume->setValue(m_volume->value() + 5);
    else if (id == "videoVolumeDown") m_volume->setValue(m_volume->value() - 5);
    else if (id == "videoNextChapter") stepChapter(1);
    else if (id == "videoPrevChapter") stepChapter(-1);
    else if (id == "videoFullscreen") setFullscreen(!isFullScreen());
    else if (id == "videoMinimize") {
        setFullscreen(false);
        window()->showMinimized();
    } else if (id == "videoCopyCoords") {
        const QPointF p = m_view->toScript(m_view->mapFromGlobal(QCursor::pos()).toPointF());
        QApplication::clipboard()->setText(QString("%1,%2").arg(qRound(p.x())).arg(qRound(p.y())));
    } else if (id == "videoStop") {
        pause();
        seekFrame(0);
    } else if (id == "videoProgressBar") {
        m_barOff = !m_barOff;
        m_seek->setVisible(!m_barOff && !m_controls->isHidden());
        if (m_floating) placePanel();
    } else if (id == "videoAspect") {
        if (hasVideo()) setAspectMode(4);
    } else if (id == "videoAspectDefault" || id == "videoAspectFull" || id == "videoAspectWide" || id == "videoAspectCinematic") {
        if (hasVideo())
            setAspectMode(id == "videoAspectDefault" ? 0 : id == "videoAspectFull" ? 1 : id == "videoAspectWide" ? 2 : 3);
    } else if (id == "videoRemove") {
        const QString p = path();
        if (p.isEmpty() || !m_tab->main()->confirm(tr("Move %1 to the recycle bin?").arg(QFileInfo(p).fileName())))
            return;
        close();
        if (QFileInfo(m_tab->audio()->wanted()) == QFileInfo(p)) m_tab->audio()->close(); // it holds the file too
        if (!QFile::moveToTrash(p))
            m_tab->main()->error(tr("Could not move %1 to the recycle bin").arg(QDir::toNativeSeparators(p)));
    }
}

void VideoBox::setAspectMode(int mode) {
    double custom = 0;
    if (mode == 4) {
        bool ok;
        const QRectF r = m_view->displayRect();
        custom = QInputDialog::getDouble(this, tr("Aspect ratio"), tr("Display aspect ratio (width / height)"),
                                         r.width() / std::max(1.0, r.height()), 0.5, 5, 4, &ok);
        if (!ok) return;
    }
    setAspect(aspectOfMode(mode, custom));
    m_tab->s().set_project_value("Video AR Mode", fs::Utf8(mode ? QString::number(mode) : QString()));
    m_tab->s().set_project_value("Video AR Value", fs::Utf8(mode == 4 ? QString::number(custom) : QString()));
}

void VideoView::contextMenuEvent(QContextMenuEvent *e) {
    if (m_box->m_tools->tool() != VisualTools::Pointer) return; // right button belongs to the tools
    auto *mw = m_box->tab()->main();
    QMenu m(this);
    const QPointF sp = toScript(e->pos());
    m.addAction(tr("Copy video position"), this, [sp] {
        QApplication::clipboard()->setText(QString("%1,%2").arg(qRound(sp.x())).arg(qRound(sp.y())));
    });
    m.addAction(m_box->playing() ? tr("Pause") : tr("Play"), m_box, &VideoBox::togglePlay);
    m.addAction(tr("Stop"), m_box, [this] { m_box->runCommand("videoStop"); });
    m.addAction(m_box->isFullScreen() ? tr("Exit full screen") : tr("Full screen"), m_box,
                [this] { m_box->setFullscreen(!m_box->isFullScreen()); });
    if (const auto screens = QGuiApplication::screens(); screens.size() > 1)
        for (int i = 0; i < screens.size(); ++i)
            m.addAction(tr("Full screen on monitor %1").arg(i + 1), m_box,
                        [this, s = screens[i]] { m_box->setFullscreen(true, s); })
                ->setEnabled(m_box->hasVideo() && !(m_box->isFullScreen() && m_box->screen() == screens[i]));
    m.addAction(m_box->detached() ? tr("Attach video") : tr("Detach video"), m_box,
                [this] { m_box->setDetached(!m_box->detached()); });
    if (m_box->tab()->playerMode())
        m.addAction(tr("Open editor"), m_box, [this] { m_box->tab()->setPlayerMode(false); });
    m.addMenu(mw->recentMenu("subs"));
    m.addMenu(mw->recentMenu("video"));
    m.addAction(mw->action("openVideo"));
    m.addAction(mw->action("openSubs"));
    m.addAction(m_box->m_barOff ? tr("Show progress bar") : tr("Hide progress bar"), m_box,
                [this] { m_box->runCommand("videoProgressBar"); });
    if (const auto &ch = m_box->chapters(); !ch.empty()) {
        auto *chMenu = m.addMenu(tr("Chapters"));
        for (size_t i = 0; i < ch.size(); ++i) {
            const qint64 f = ch[i].first;
            auto *a = chMenu->addAction(QString("%1\t[%2]").arg(fs::menuText(ch[i].second), fs::fmtTime(m_box->timeAt(f))), m_box,
                                        [this, f] { m_box->seekFrame(f); });
            a->setCheckable(true); // the one playing
            a->setChecked(f <= m_box->frame() && (i + 1 == ch.size() || ch[i + 1].first > m_box->frame()));
        }
    }
    // Kainote's streams: the video's audio tracks and the subtitles in it, the ones heard and edited checked
    if (const QString path = m_box->path(); !path.isEmpty()) {
        const auto audio = fsb::audio_tracks(fs::Utf8(path));
        auto *au = m_box->tab()->audio();
        if (audio.size() > 1) {
            auto *aMenu = m.addMenu(tr("Audio streams"));
            for (const auto &t : audio) {
                auto *a = aMenu->addAction(fs::menuText(MainWindow::trackName(t)), m_box, [au, path, i = t.index] { au->open(path, true, i); });
                a->setCheckable(true);
                a->setChecked(au->path() == path && au->track() == t.index);
            }
        }
        if (const auto subs = fsb::subtitle_tracks(fs::Utf8(path)); !subs.empty()) {
            auto *sMenu = m.addMenu(tr("Subtitle streams"));
            const auto [from, loaded] = m_box->tab()->embedded();
            for (const auto &t : subs) {
                auto *a = sMenu->addAction(fs::menuText(MainWindow::trackName(t)), m_box, [mw, tab = m_box->tab(), path, i = t.index] {
                    if (mw->maybeSave(tab)) tab->openEmbedded(path, i);
                });
                a->setCheckable(true); // the one in the editor
                a->setChecked(loaded == int(t.index) && QFileInfo(from) == QFileInfo(path));
            }
        }
    }
    // Aegisub's aspect ratio modes, kept in the script's Video AR Mode/Value
    auto *arMenu = m.addMenu(tr("Change aspect ratio"));
    const int cur = fs::q(m_box->tab()->s().project_value("Video AR Mode")).toInt();
    const char *modes[] = {QT_TR_NOOP("Default"), QT_TR_NOOP("Full screen (4:3)"), QT_TR_NOOP("Widescreen (16:9)"),
                           QT_TR_NOOP("Cinematic (2.35)"), QT_TR_NOOP("Custom...")};
    for (int i = 0; i < 5; ++i) {
        auto *a = arMenu->addAction(tr(modes[i]), m_box, [this, i] { m_box->setAspectMode(i); });
        a->setCheckable(true);
        a->setChecked(i == cur);
    }
    m.addSeparator();
    for (const char *id : {"saveFrameSubs", "copyFrameSubs", "saveFrame", "copyFrame", "saveFrameSubsOnly",
                           "copyFrameSubsOnly"})
        m.addAction(mw->action(id));
    m.addSeparator();
    m.addAction(mw->action("closeVideo"));
    m.addAction(tr("Remove video"), m_box, [this] { m_box->runCommand("videoRemove"); })
        ->setEnabled(!m_box->path().isEmpty());
    m.exec(e->globalPos());
}

// ---- box ----------------------------------------------------------------------

namespace {
// The seek bar with the keyframes and chapters marked, the chapters named in tooltips (Kainote).
// A click jumps there, Shift+click to the nearest keyframe; the wheel steps a frame, with Shift a
// keyframe (Aegisub)
class SeekBar : public QSlider {
public:
    explicit SeekBar(VideoBox *box) : QSlider(Qt::Horizontal, box), m_box(box) {
        setFocusPolicy(Qt::NoFocus); // its keys would move it without the video; the window's keys seek
    }

protected:
    void paintEvent(QPaintEvent *e) override {
        QSlider::paintEvent(e);
        QPainter p(this);
        const auto t = track();
        const auto &kf = m_box->tab()->keyframes();
        // shortcut: a video's own keyframes (a thousand an episode) would fill the bar, so they show only when
        // a few pixels apart, as a loaded scene-change list is; a zoomed bar if people want them all
        if (!kf.empty() && kf.size() * 4 <= size_t(std::max(0, t.second)) &&
            QSettings().value("video/sliderKeyframes", true).toBool()) { // Aegisub's Show keyframes in slider
            QColor c = palette().color(QPalette::Text);
            c.setAlpha(110);
            p.setPen(c);
            int last = INT_MIN;
            for (const auto f : kf)
                if (const int x = xAt(f, t); x != last) { // one line a pixel
                    p.drawLine(x, height() - height() / 4, x, height());
                    last = x;
                }
        }
        p.setPen(QPen(palette().color(QPalette::Highlight), 2));
        for (const auto &c : m_box->chapters()) {
            const int x = xAt(c.first, t);
            p.drawLine(x, 0, x, height() / 3);
            p.drawLine(x, height() - height() / 3, x, height());
        }
    }
    bool event(QEvent *e) override {
        if (e->type() != QEvent::ToolTip) return QSlider::event(e);
        const auto *h = static_cast<QHelpEvent *>(e);
        const auto t = track();
        for (const auto &[f, title] : m_box->chapters())
            if (std::abs(xAt(f, t) - h->pos().x()) <= 4) {
                QToolTip::showText(h->globalPos(), QString("%1 [%2]").arg(title, fs::fmtTime(m_box->timeAt(f))), this);
                return true;
            }
        QToolTip::hideText();
        return true;
    }
    void mousePressEvent(QMouseEvent *e) override {
        QStyleOptionSlider o;
        initStyleOption(&o);
        const bool onHandle =
            style()->subControlRect(QStyle::CC_Slider, &o, QStyle::SC_SliderHandle, this).contains(e->position().toPoint());
        const bool shift = e->modifiers() & Qt::ShiftModifier;
        if (e->button() != Qt::LeftButton || (onHandle && !shift)) return QSlider::mousePressEvent(e);
        const auto t = track();
        const qint64 f = QStyle::sliderValueFromPosition(minimum(), maximum(), e->position().toPoint().x() - t.first, t.second);
        if (shift) {
            const auto &kf = m_box->tab()->keyframes();
            if (kf.empty()) return;
            auto it = std::lower_bound(kf.begin(), kf.end(), f);
            if (it == kf.end() || (it != kf.begin() && f - *std::prev(it) < *it - f)) --it;
            return m_box->seekFrame(*it);
        }
        m_box->seekFrame(f);
        QSlider::mousePressEvent(e); // the handle is under the mouse now: dragging on goes on seeking
    }
    void wheelEvent(QWheelEvent *e) override {
        const int d = m_wheel.take(e->angleDelta().y() ? e->angleDelta().y() : e->angleDelta().x());
        if (!d) return;
        if (e->modifiers() & Qt::ShiftModifier)
            m_box->tab()->main()->action(d > 0 ? "prevKeyframe" : "nextKeyframe")->trigger();
        else m_box->stepFrames(-d);
    }

private:
    // where the handle's centre runs: the left end and the length, asked of the style once
    std::pair<int, int> track() const {
        QStyleOptionSlider o;
        initStyleOption(&o);
        const QRect g = style()->subControlRect(QStyle::CC_Slider, &o, QStyle::SC_SliderGroove, this);
        const QRect h = style()->subControlRect(QStyle::CC_Slider, &o, QStyle::SC_SliderHandle, this);
        return {g.x() + h.width() / 2, g.width() - h.width()};
    }
    int xAt(qint64 frame, std::pair<int, int> t) const {
        return t.first + QStyle::sliderPositionFromValue(minimum(), maximum(), int(frame), t.second);
    }
    VideoBox *m_box;
    WheelNotches m_wheel;
};

QToolButton *button(QWidget *parent, const char *name, const QString &tip) {
    auto *b = new QToolButton(parent);
    b->setIcon(icon(name, QColor(0x4cc38a)));
    b->setToolTip(tip);
    b->setAutoRaise(true);
    b->setFixedSize(26, 26);
    return b;
}
} // namespace

VideoBox::VideoBox(TabPanel *tab) : QWidget(tab), m_tab(tab), m_media(std::make_shared<VideoMedia>()) {
    // off: every frame is converted to RGBA on the CPU as a saved frame is, to compare the two
    m_media->planes = QSettings().value("video/planes", true).toBool();
    m_worker = new FrameWorker(m_media);
    m_worker->moveToThread(&m_thread);
    connect(&m_thread, &QThread::finished, m_worker, &QObject::deleteLater);
    m_thread.start();
    connect(m_worker, &FrameWorker::ready, this, [this](quint64, qint64 frame, const VideoPicture &pic, const SubsPicture &subs) {
        if (hasVideo()) m_view->setFrame(pic, subs); // not a frame that was on its way as the video closed
        if (m_playing && frame != m_playLast) {
            m_playLast = frame;
            ++m_playShown;
        }
        // a tool's handles come and go with the line's frames (Aegisub redraws them on each frame);
        // the move tool marks where the line is on each, and it and the position tool the other lines on it
        const int tool = m_tools->tool();
        if (const bool shown = m_tools->shown();
            shown != m_toolsShown || tool == VisualTools::Pos || tool == VisualTools::Move) {
            m_toolsShown = shown;
            m_view->updateOverlay();
        }
        m_busy = false;
        if (m_pending) {
            m_pending = false;
            request();
        }
    });
    connect(m_worker, &FrameWorker::failed, this, [this](const QString &e) { m_tab->main()->status(e); });

    auto *v = new QVBoxLayout(this);
    v->setContentsMargins(0, 0, 0, 0);
    v->setSpacing(2);
    m_view = new VideoView(this);
    v->addWidget(m_view, 1);
    m_seek = new SeekBar(this);
    v->addWidget(m_seek);
    connect(m_seek, &QSlider::sliderMoved, this, [this](int f) { seekFrame(f); });

    m_controls = new QWidget(this);
    auto *row = new QHBoxLayout(m_controls);
    row->setContentsMargins(2, 0, 2, 0);
    row->setSpacing(2);
    auto *prev = button(m_controls, "player-skip-back", tr("Previous file"));
    auto *playBtn = button(m_controls, "player-play-filled", tr("Play / Pause"));
    auto *playLine = button(m_controls, "player-track-next", tr("Play the current line"));
    auto *stop = button(m_controls, "player-stop-filled", tr("Stop"));
    auto *next = button(m_controls, "player-skip-forward", tr("Next file"));
    for (auto *b : {prev, playBtn, playLine, stop, next}) row->addWidget(b);
    // Shift+click assigns the key of the command the button runs (Kainote)
    prev->setProperty("command", "videoPrevFile");
    playBtn->setProperty("command", "videoPlay");
    playLine->setProperty("command", "playVideoLine");
    stop->setProperty("command", "videoStop");
    next->setProperty("command", "videoNextFile");
    connect(prev, &QToolButton::clicked, this, [this] { openSibling(-1); });
    connect(next, &QToolButton::clicked, this, [this] { openSibling(1); });
    connect(playBtn, &QToolButton::clicked, this, &VideoBox::togglePlay);
    connect(playLine, &QToolButton::clicked, this, [this] { m_tab->playLine(m_tab->active()); });
    connect(stop, &QToolButton::clicked, this, [this] {
        pause();
        seekFrame(0);
    });
    // Kainote's full screen panel: the visual tools shown or not, with subtitles to edit by default
    m_fsToolbar = new QCheckBox(tr("Show toolbar"), m_controls);
    m_fsToolbar->hide();
    row->addWidget(m_fsToolbar);
    connect(m_fsToolbar, &QCheckBox::toggled, this, [this](bool on) {
        QSettings().setValue("video/fullscreenToolbar", on);
        if (!isFullScreen()) return;
        m_toolRow->setVisible(on);
        floatPanel(!on);
    });
    m_idle = new QTimer(this);
    m_idle->setSingleShot(true);
    m_idle->setInterval(1000);
    connect(m_idle, &QTimer::timeout, this, &VideoBox::hideIdle);
    m_timeField = new QLineEdit(m_controls);
    m_timeField->setReadOnly(true);
    m_timeField->setMinimumWidth(fontMetrics().horizontalAdvance("0:00:00,000; 000000; 00; -00000ms, -00000ms") + 12);
    row->addWidget(m_timeField, 1);
    m_volume = new QSlider(Qt::Horizontal, m_controls);
    m_volume->setRange(0, 100);
    m_volume->setValue(QSettings().value("audio/volume", 80).toInt()); // the audio panel's: one player plays both
    m_volume->setMaximumWidth(110);
    m_volume->setToolTip(tr("Volume"));
    row->addWidget(m_volume);
    connect(m_volume, &QSlider::valueChanged, this, [this](int v) {
        m_tab->audio()->changeVolume(v);
    });
    v->addWidget(m_controls);

    m_tools = new VisualTools(this);
    m_toolRow = new QWidget(this);
    auto *rows = new QVBoxLayout(m_toolRow);
    rows->setContentsMargins(2, 0, 2, 0);
    rows->setSpacing(0);
    auto *tr_ = new QHBoxLayout;
    rows->addLayout(tr_);
    tr_->addWidget(m_tools->toolRow(m_toolRow), 1);
    // short names that differ from their first word on, and the whole sentence in the tooltip
    m_seekOn = new ElideCombo(m_toolRow);
    m_playOn = new ElideCombo(m_toolRow);
    const auto choices = [](QComboBox *c, const QString &what, std::initializer_list<std::pair<QString, QString>> list) {
        for (const auto &[name, whole] : list) {
            c->addItem(name);
            c->setItemData(c->count() - 1, whole, Qt::ToolTipRole);
        }
        const auto tell = [c, what] { c->setToolTip(what + "\n" + c->currentData(Qt::ToolTipRole).toString()); };
        connect(c, &QComboBox::currentIndexChanged, c, tell);
        tell();
    };
    choices(m_seekOn, tr("Move video to selected line on:"),
            {{tr("Double-click"), tr("Double-clicking a line (always on)")},
             {tr("Every change"), tr("Every line change")},
             {tr("Click / edit (paused)"), tr("Clicking a line or editing when paused")},
             {tr("Click / edit"), tr("Clicking a line or editing")},
             {tr("Edit (paused)"), tr("Editing line when paused")},
             {tr("Edit"), tr("Editing")}});
    choices(m_playOn, tr("On moving to another line play:"),
            {{tr("Do not play"), tr("Nothing")},
             {tr("Audio to line end"), tr("Audio to line end")},
             {tr("Video to line end"), tr("Video and audio to line end")},
             {tr("Video to next line"), tr("Video and audio to next line start")}});
    QSettings st;
    m_seekOn->setCurrentIndex(st.value("video/seekOn", SeekClickOrEditPaused).toInt());
    m_playOn->setCurrentIndex(st.value("video/playOn", PlayNothing).toInt());
    connect(m_seekOn, &QComboBox::currentIndexChanged, this, [](int i) { QSettings().setValue("video/seekOn", i); });
    connect(m_playOn, &QComboBox::currentIndexChanged, this, [](int i) { QSettings().setValue("video/playOn", i); });
    // as wide as their texts when there is room, else down to ten characters (the list shows them whole)
    for (auto *c : {m_seekOn, m_playOn}) c->setMinimumWidth(10 * c->fontMetrics().averageCharWidth());
    tr_->addWidget(m_playOn); // Kainote order: play mode, then seek mode
    tr_->addWidget(m_seekOn);
    // the tool's options below, like Aegisub's sub-toolbar: one row next to the modes did not fit
    // a video in the default layout
    rows->addWidget(m_tools->options());
    v->addWidget(m_toolRow);

    m_timer = new QTimer(this);
    m_timer->setTimerType(Qt::PreciseTimer);
    m_timer->setInterval(5);
    connect(m_timer, &QTimer::timeout, this, &VideoBox::tick);
    connect(theme::notifier(), &theme::Notifier::changed, this, &VideoBox::updateTimeField); // its keyframe colour
    updateTimeField();
}

VideoBox::~VideoBox() {
    *m_openCancel = true;
    m_worker->latest = ~0ull; // drop queued renders
    m_thread.quit();
    m_thread.wait();
}

int VideoBox::seekOn() const { return m_seekOn->currentIndex(); }
int VideoBox::playOn() const { return m_playOn->currentIndex(); }

std::vector<std::int64_t> VideoBox::timecodes() const { return m_timecodes; }
std::vector<std::int64_t> VideoBox::keyframes() const { return m_keyframes; }

void VideoBox::setTimecodes(std::vector<std::int64_t> tc) {
    if (tc.empty()) {
        if (hasVideo() && m_videoTimecodes.empty()) return; // a dummy keeps its constant rate
        tc = m_videoTimecodes; // none without a video
    }
    m_timecodes = std::move(tc);
    m_scriptAt = -2; // frame times moved
    updateTimeField();
}

void VideoBox::open(const QString &path, qint64 frame, double ar) {
    const QString name = QFileInfo(path).fileName();
    m_tab->main()->status(tr("Indexing %1…").arg(name));
    *m_openCancel = true; // a file still indexing is replaced
    m_openCancel = std::make_shared<std::atomic_bool>(false);
    m_opening = path;
    auto media = m_media;
    auto cancel = m_openCancel;
    const QString cache = QStandardPaths::writableLocation(QStandardPaths::CacheLocation) + "/bsindex";
    QMetaObject::invokeMethod(m_worker, [this, media, path, name, cache, cancel, frame, ar] {
        QString err;
        std::vector<std::pair<qint64, QString>> chapters; // start ms, title
        try {
            // built outside the lock: the GUI thread can grab or close meanwhile
            const fs::PercentProgress progress([this, name, cancel](int pct) {
                QMetaObject::invokeMethod(this, [this, name, pct, cancel] {
                    if (!*cancel) m_tab->main()->status(tr("Indexing %1… %2%").arg(name, QString::number(pct)));
                });
                return !*cancel;
            });
            auto v = fsb::open_video(fs::Utf8(path), fs::Utf8(cache), progress);
            // a fresh renderer: the last video's attached fonts go with it; the subtitles come
            // again from opened() (Aegisub's subtitles provider per video)
            auto r = fsb::new_renderer();
            r->load_attached_fonts(fs::Utf8(path));
            for (const auto &c : fsb::chapters(fs::Utf8(path)))
                chapters.emplace_back(c.start, c.title.empty() ? tr("Chapter %1").arg(chapters.size() + 1)
                                                               : fs::q(c.title));
            const auto info = v->info();
            std::lock_guard g(media->m);
            if (!*cancel) {
                media->width = info.width;
                media->height = info.height;
                media->video.emplace(std::move(v));
                media->renderer.emplace(std::move(r));
                media->forget();
            }
        } catch (const rust::Error &e) {
            err = QString::fromUtf8(e.what());
        }
        QMetaObject::invokeMethod(this, [this, path, err, cancel, frame, ar, chapters] {
            if (*cancel) { // closed, or replaced by a newer open (which has its own status)
                if (cancel == m_openCancel) m_tab->main()->status(QString());
                return;
            }
            m_opening.clear();
            if (!err.isEmpty()) {
                m_tab->main()->error(err);
                return;
            }
            {
                std::lock_guard g(m_media->m); // released before opened(): its slots lock it again
                const auto &v = **m_media->video;
                m_info = v.info();
                const auto tc = v.timecodes(), kf = v.keyframes();
                m_timecodes.assign(tc.begin(), tc.end());
                m_keyframes.assign(kf.begin(), kf.end());
            }
            m_videoTimecodes = m_timecodes;
            m_videoSarNum = m_info.sar_num;
            m_videoSarDen = m_info.sar_den;
            if (ar > 0) setAspect(ar);
            m_frames = m_info.frames;
            m_dummyFps = 0;
            m_dummySpec.clear();
            m_path = path;
            m_frame = std::clamp<qint64>(frame, 0, std::max<qint64>(0, m_frames - 1));
            m_scriptAt = -2;
            m_ycbcr.reset();
            syncMatrix();
            m_seek->setRange(0, int(std::max<qint64>(0, m_frames - 1)));
            m_chapters.clear();
            for (const auto &[ms, title] : chapters) m_chapters.emplace_back(frameAtStart(ms), title);
            m_tab->main()->status(QString());
            cleanIndexCache(m_path);
            emit opened();
        });
    });
}

void VideoBox::setAspect(double ar) {
    if (ar > 0) {
        m_info.sar_num = int(ar * m_info.height * 1000);
        m_info.sar_den = std::max(1, m_info.width * 1000);
    } else {
        m_info.sar_num = m_videoSarNum;
        m_info.sar_den = m_videoSarDen;
    }
    m_view->updateOverlay();
    m_tab->fitVideo();
}

double VideoBox::aspectOfMode(int mode, double custom) {
    const double ar[] = {0, 4.0 / 3, 16.0 / 9, 2.35, std::clamp(custom, 0.0, 5.0)};
    return mode > 0 && mode < 5 ? ar[mode] : 0;
}

QString VideoBox::dummySpec(double fps, qint64 frames, int w, int h, QColor c, bool pattern) {
    return QString("?dummy:%1:%2:%3:%4:%5:%6:%7:%8")
        .arg(QString::number(fps, 'g', 10))
        .arg(frames)
        .arg(w)
        .arg(h)
        .arg(c.red())
        .arg(c.green())
        .arg(c.blue())
        .arg(pattern ? "c" : "");
}

bool VideoBox::openDummy(const QString &spec) {
    const QStringList t = spec.mid(7).split(':');
    if (!spec.startsWith("?dummy:") || t.size() != 8) return false;
    bool ok = true;
    const auto num = [&](int k, qint64 lo, qint64 hi) {
        const qint64 v = t[k].toLongLong(&ok);
        if (v < lo || v > hi) ok = false;
        return v;
    };
    double fps = t[0].toDouble();
    if (const QStringList nd = t[0].split('/'); nd.size() == 2 && nd[1].toDouble() > 0) fps = nd[0].toDouble() / nd[1].toDouble();
    const qint64 frames = num(1, 1, kMaxDummyFrames);
    if (!ok) return false;
    const int w = int(num(2, 16, 8192));
    if (!ok) return false;
    const int h = int(num(3, 16, 8192));
    if (!ok) return false;
    int rgb[3];
    for (int k = 0; k < 3 && ok; ++k) rgb[k] = int(num(4 + k, 0, 255));
    if (!ok || !(fps > 0 && fps <= 1000)) return false;
    const qint64 ms = qint64(frames * 1000 / fps);
    *m_openCancel = true; // a video still being indexed would replace it
    m_opening.clear();
    {
        std::lock_guard g(m_media->m);
        m_media->video.reset();
        m_media->forget();
        m_media->cached = QImage();
        m_media->shown = {};
        m_media->planePool.clear();
        m_media->dummyColor = QColor(rgb[0], rgb[1], rgb[2]);
        m_media->dummyPattern = t[7] == "c";
        m_media->width = w;
        m_media->height = h;
        if (!m_media->renderer) m_media->renderer.emplace(fsb::new_renderer());
    }
    m_videoTimecodes.clear();
    m_videoSarNum = m_videoSarDen = 0;
    m_info = {};
    m_info.width = w;
    m_info.height = h;
    m_info.fps = fps;
    m_info.frames = frames;
    m_info.duration_ms = ms;
    m_frames = m_info.frames;
    m_dummyFps = fps;
    m_dummySpec = spec;
    m_timecodes.clear();
    m_timecodes.reserve(size_t(m_frames) + 1);
    for (qint64 f = 0; f <= m_frames; ++f) m_timecodes.push_back(qint64(f * 1000 / fps));
    m_keyframes.clear();
    m_chapters.clear();
    m_path.clear();
    m_frame = 0;
    m_scriptAt = -2;
    m_seek->setRange(0, int(std::max<qint64>(0, m_frames - 1)));
    emit opened();
    return true;
}

void VideoBox::close() {
    pause();
    *m_openCancel = true; // else the lock below waits for the indexing to finish
    m_opening.clear();
    {
        std::lock_guard g(m_media->m);
        m_media->video.reset();
        m_media->forget();
        m_media->cached = QImage();
        m_media->shown = {};
        m_media->planePool.clear();
    }
    m_videoTimecodes.clear();
    m_timecodes.clear(); // a timecodes file's are read again for no video, by the tab
    m_videoSarNum = m_videoSarDen = 0;
    m_frames = 0;
    m_chapters.clear();
    m_path.clear();
    m_dummySpec.clear();
    m_info = {};
    m_view->setFrame({}, {});
    emit opened();
}

void VideoBox::stepChapter(int dir) {
    const auto by = [](const auto &c) { return c.first; };
    if (dir > 0) {
        const auto it = std::ranges::upper_bound(m_chapters, m_frame, {}, by);
        if (it != m_chapters.end()) seekFrame(it->first);
    } else {
        const auto it = std::ranges::lower_bound(m_chapters, m_frame, {}, by);
        if (it != m_chapters.begin()) seekFrame(std::prev(it)->first);
    }
}

qint64 VideoBox::frameAt(qint64 ms) const {
    if (m_timecodes.empty()) return 0;
    auto it = std::upper_bound(m_timecodes.begin(), m_timecodes.end(), ms);
    const qint64 f = qint64(it - m_timecodes.begin()) - 1;
    return std::clamp<qint64>(f, 0, lastFrame());
}

qint64 VideoBox::frameAtStart(qint64 ms) const {
    if (m_timecodes.empty()) return 0;
    const auto it = std::lower_bound(m_timecodes.begin(), m_timecodes.end(), ms);
    return std::clamp<qint64>(qint64(it - m_timecodes.begin()), 0, lastFrame());
}

qint64 VideoBox::timeAt(qint64 frame) const {
    if (m_timecodes.empty()) return 0;
    const qint64 n = qint64(m_timecodes.size());
    if (frame < n) return m_timecodes[size_t(std::max<qint64>(0, frame))];
    const qint64 last = n > 1 ? m_timecodes[n - 1] - m_timecodes[n - 2] : 40;
    return m_timecodes[n - 1] + (frame - n + 1) * last;
}

void VideoBox::seekMs(qint64 ms) { seekFrame(frameAt(ms)); }

void VideoBox::stepFrames(int n) {
    const qint64 from = m_frame;
    seekFrame(m_frame + n);
    if (std::abs(n) == 1 && m_frame != from) emit stepped(std::min(from, m_frame));
}

void VideoBox::seekFrame(qint64 n) {
    if (!hasVideo()) return;
    n = std::clamp<qint64>(n, 0, m_frames - 1);
    m_frame = n;
    if (m_playing) {
        m_playStartMs = time();
        m_clock.restart();
        if (m_tab->audio()->hasAudio()) m_tab->audio()->play(time(), m_playEnd >= 0 ? m_playEnd : m_info.duration_ms, true);
    }
    request();
    m_seek->setValue(int(n));
    updateTimeField();
    emit timeChanged(time(), n);
}

void VideoBox::request() {
    if (!hasVideo()) return;
    ensureScript();
    if (m_busy) {
        m_pending = true;
        return;
    }
    m_busy = true;
    const quint64 id = ++m_reqId;
    m_worker->latest = id;
    QMetaObject::invokeMethod(m_worker, "render", Qt::QueuedConnection, Q_ARG(quint64, id), Q_ARG(qint64, m_frame),
                              Q_ARG(qint64, time()), Q_ARG(bool, true));
}

// Aegisub's export strategy: right after an edit libass gets only the lines of
// the shown frame (cheap for long scripts); the whole script once another frame
// is wanted, since edits and seeks tend to come in runs. A renderer that still
// holds the whole script of before the edit brings it up to date by the changed
// lines instead, for either request (fs-bridge's track.rs).
void VideoBox::loadScript(bool shownFrameOnly) {
    auto subs = m_tab->s().render_subs(m_tab->hideOriginal(), shownFrameOnly ? time() : -1);
    {
        std::lock_guard g(m_media->subsM);
        m_media->subs = std::move(subs);
    }
    m_scriptAt = shownFrameOnly ? m_frame : -1;
}

void VideoBox::ensureScript() {
    if (m_scriptAt != -1 && m_scriptAt != m_frame) loadScript(false);
}

void VideoBox::syncMatrix() {
    const QString h = fs::q(m_tab->s().info_value("YCbCr Matrix"));
    if (m_path.isEmpty() || h == m_ycbcr) return;
    m_ycbcr = h;
    {
        std::lock_guard g(m_media->m);
        if (!m_media->video) return;
        (*m_media->video)->set_ycbcr_header(fs::Utf8(h));
        m_media->forget();
    }
    request();
}

void VideoBox::subsChanged() {
    syncMatrix();
    if (hasVideo()) loadScript(true);
    else m_scriptAt = -2; // built when a video opens
    m_tools->reload();
    m_view->updateOverlay();
    request();
}

void VideoBox::lineChanged() {
    m_tools->reload();
    m_view->updateOverlay();
    updateTimeField();
}

void VideoBox::play() {
    if (!hasVideo() || m_playing) return;
    // from the last frame there is nothing left to play but a click of audio as long as one
    // frame: play from the start, as media players do
    if (m_playEnd < 0 && m_frame >= m_frames - 1) seekFrame(0);
    m_playing = true;
    m_playFrom = m_frame;
    m_playShown = 0;
    m_playLast = m_frame; // shown already: the frames after it are the ones played
    m_playStartMs = time();
    m_clock.restart();
    if (m_tab->audio()->hasAudio()) m_tab->audio()->play(time(), m_playEnd >= 0 ? m_playEnd : m_info.duration_ms, true);
    m_timer->start();
}

void VideoBox::pause() {
    if (!m_playing) return;
    m_playing = false;
    m_playEnd = -1;
    m_timer->stop();
    m_tab->audio()->stop();
}

void VideoBox::togglePlay() {
    if (m_playing) pause();
    else play();
}

void VideoBox::playRange(qint64 from, qint64 to) {
    if (!hasVideo()) return;
    pause();
    seekMs(from);
    m_playEnd = to;
    play();
}

void VideoBox::tick() {
    auto *audio = m_tab->audio();
    qint64 pos = audio->hasAudio() && audio->playing() ? audio->positionMs() : m_playStartMs + m_clock.elapsed();
    if (m_playEnd >= 0 && pos >= m_playEnd) {
        pause();
        return;
    }
    if (pos >= m_info.duration_ms) {
        pause();
        if (m_frame != m_frames - 1) seekFrame(m_frames - 1); // the end shows the last frame, whichever tick got there
        return;
    }
    // only ever on: the audio's clock does not run back, and where the clock changes hands (the
    // audio ending before the video) a frame shown is not followed by one before it
    const qint64 f = frameAt(pos);
    if (f > m_frame) {
        m_frame = f;
        request();
        m_seek->setValue(int(f));
        updateTimeField();
        emit timeChanged(time(), f);
    }
}

void VideoBox::updateTimeField() {
    const qint64 t = time();
    QString s = QString("%1:%2:%3,%4; %5")
                    .arg(t / 3600000)
                    .arg(t / 60000 % 60, 2, 10, QChar('0'))
                    .arg(t / 1000 % 60, 2, 10, QChar('0'))
                    .arg(t % 1000, 3, 10, QChar('0'))
                    .arg(m_frame);
    const int row = m_tab->active();
    if (row >= 0 && size_t(row) < m_tab->s().row_count()) {
        const auto r = m_tab->s().row(size_t(row));
        s += QString("; %1; %2ms, %3ms").arg(m_frame - frameAt(r.start)).arg(t - r.start).arg(t - r.end);
    }
    m_timeField->setText(s);
    const bool kf = std::binary_search(m_keyframes.begin(), m_keyframes.end(), m_frame);
    // under the theme's own text colour
    const bool light = palette().color(QPalette::Text).lightness() < 128;
    m_timeField->setStyleSheet(!kf ? "" : light ? "background: #ffe08a" : "background: #7a5a10");
}

void VideoBox::setPlayerMode(bool on) { m_toolRow->setVisible(!on); }

void VideoBox::undock() {
    auto *sp = qobject_cast<QSplitter *>(parentWidget());
    m_fsParent = parentWidget();
    m_fsIndex = sp ? sp->indexOf(this) : -1;
    setParent(nullptr);
    setAttribute(Qt::WA_QuitOnClose, false); // closing the main window still quits
}

void VideoBox::dock() {
    if (auto *sp = qobject_cast<QSplitter *>(m_fsParent)) sp->insertWidget(m_fsIndex, this);
    else setParent(m_fsParent);
    show();
}

void VideoBox::showVolume(int percent) {
    const QSignalBlocker b(m_volume);
    m_volume->setValue(percent);
}

void VideoBox::setFullscreen(bool on, QScreen *on_screen) {
    if (on) {
        QScreen *target = on_screen ? on_screen : screen(); // still the main window's while docked
        if (isFullScreen() && target == screen()) return;
        if (isFullScreen()) {
            showNormal(); // to another monitor (Kainote)
        } else {
            if (!m_detached) undock();
            const QSignalBlocker block(m_fsToolbar);
            m_fsToolbar->setChecked(QSettings().value("video/fullscreenToolbar", !m_tab->playerMode()).toBool());
            m_fsToolbar->show();
            m_toolRow->setVisible(m_fsToolbar->isChecked());
        }
        floatPanel(!m_fsToolbar->isChecked());
        // Qt fills the screen the window is on; an undocked box's old position means nothing
        if (!m_detached || target != screen()) move(target->geometry().topLeft());
        showFullScreen();
    } else {
        if (!isFullScreen()) return;
        floatPanel(false);
        showNormal();
        if (!m_detached) dock();
        m_fsToolbar->hide();
        m_toolRow->setVisible(!m_tab->playerMode());
        // Kainote's: the grid finds the line seen last in full screen
        if (!m_tab->path().isEmpty() && QSettings().value("grid/visibleAfterFullscreen", false).toBool())
            m_tab->grid()->selectNear(m_tab->videoTime());
    }
    m_view->updateOverlay();
}

// In full screen without the visual tools the panel lies over the picture, so that it comes and goes
// without moving it: after a second with the mouse still it hides, the cursor with it, and the
// bottom edge brings it back (Kainote)
void VideoBox::floatPanel(bool on) {
    if (on == m_floating) return;
    m_floating = on;
    auto *v = static_cast<QVBoxLayout *>(layout());
    if (on) {
        v->removeWidget(m_seek);
        v->removeWidget(m_controls);
    } else {
        m_idle->stop();
        showPointer();
        v->insertWidget(1, m_seek);
        v->insertWidget(2, m_controls);
    }
    m_seek->setAutoFillBackground(on);
    m_controls->setAutoFillBackground(on);
    showPanel(true);
    if (!on) return;
    m_idleAt = QCursor::pos();
    m_idle->start();
}

void VideoBox::showPanel(bool on) {
    m_controls->setVisible(on);
    m_seek->setVisible(on && !m_barOff);
    if (m_floating) placePanel();
}

void VideoBox::placePanel() {
    m_panelTop = height();
    for (QWidget *w : {m_controls, static_cast<QWidget *>(m_seek)}) {
        if (w == m_seek && m_barOff) continue;
        const int h = w->sizeHint().height();
        m_panelTop -= h;
        w->setGeometry(0, m_panelTop, width(), h);
        w->raise();
    }
}

void VideoBox::resizeEvent(QResizeEvent *e) {
    QWidget::resizeEvent(e);
    if (m_floating) placePanel();
}

void VideoBox::showPointer() {
    // a tool picked meanwhile has set its own
    if (m_view->cursor().shape() == Qt::BlankCursor) m_view->setCursor(m_pointer);
}

void VideoBox::pointerMoved(QPoint global) {
    // hiding the panel or the cursor makes a move of its own, at the same place
    if (!m_floating || (global - m_idleAt).manhattanLength() < 2) return;
    m_idleAt = global;
    showPointer();
    if (m_controls->isHidden() && mapFromGlobal(global).y() >= m_panelTop) showPanel(true);
    m_idle->start();
}

void VideoBox::hideIdle() {
    if (!m_floating) return;
    m_idleAt = QCursor::pos();
    const QPoint at = mapFromGlobal(m_idleAt);
    if (QApplication::mouseButtons() != Qt::NoButton || QApplication::activePopupWidget() || QApplication::activeModalWidget() ||
        (rect().contains(at) && at.y() >= m_panelTop)) {
        m_idle->start(); // in use
        return;
    }
    if (m_controls->isAncestorOf(QApplication::focusWidget()) || m_seek->hasFocus()) m_view->setFocus();
    showPanel(false);
    if (m_view->cursor().shape() == Qt::BlankCursor) return;
    m_pointer = m_view->cursor();
    m_view->setCursor(Qt::BlankCursor);
    m_view->updateOverlay(); // the pointer tool's cross goes with it
}

void VideoBox::setDetached(bool on) {
    if (on == m_detached) return;
    setFullscreen(false);
    QSettings st;
    if (on) {
        undock();
        setWindowTitle(m_tab->title() + " - FS Editor");
        if (!restoreGeometry(st.value("video/detachedGeometry").toByteArray())) resize(800, 520);
        show();
    } else {
        st.setValue("video/detachedGeometry", saveGeometry());
        dock();
    }
    m_detached = on;
    m_view->updateOverlay();
}

void VideoBox::closeEvent(QCloseEvent *e) {
    if (!m_detached) return QWidget::closeEvent(e);
    e->ignore();
    QTimer::singleShot(0, this, [this] { setDetached(false); }); // not while the window is closing
}

void VideoBox::resetZoom() { m_view->setZoom({0, 0, 1, 1}); }

void VideoBox::zoomMode() {
    if (m_view->zoomed()) return resetZoom();
    // the zoom starts at video/zoomPercent of the frame's size; a drag then picks another part
    const double f = std::clamp(QSettings().value("video/zoomPercent", 200).toInt(), 100, 1000) / 100.0;
    m_view->zoomBy(1 / f, m_view->displayRect().center());
    m_zoomMode = true;
}

void VideoView::resetPan() {
    QRectF z = m_zoom;
    z.moveCenter({0.5, 0.5});
    setZoom(z, m_shrink);
}

void VideoBox::focusSeek() { m_seek->setFocus(); }

void VideoView::zoomScale(double scale) {
    const double vh = m_box->info().height;
    if (vh <= 0) return;
    // the part of the frame that fits at that scale; more than all of it draws the frame smaller
    const double s = displayRect().height() / m_shrink * devicePixelRatioF() / (scale * vh);
    if (s >= 1) return setZoom({0, 0, 1, 1}, 1 / s);
    QRectF z(0, 0, std::max(s, 0.1), std::max(s, 0.1));
    const double w = z.width();
    z.moveCenter(m_zoom.center());
    z.moveLeft(std::clamp(z.left(), 0.0, 1 - w));
    z.moveTop(std::clamp(z.top(), 0.0, 1 - w));
    setZoom(z);
}

QImage VideoBox::grabFrame(Grab mode) {
    if (!hasVideo()) return {};
    ensureScript();
    std::lock_guard g(m_media->m);
    QImage img;
    try {
        if (mode == SubsOnly) {
            img = QImage(m_media->width, m_media->height, QImage::Format_RGBA8888_Premultiplied);
            img.fill(Qt::transparent);
        } else {
            img = decode(*m_media, m_frame);
        }
        if (mode != Raw && m_media->renderer) {
            const rust::Slice<uint8_t> px(img.bits(), size_t(img.sizeInBytes()));
            const size_t w = size_t(img.width()), h = size_t(img.height());
            if (auto s = m_media->takeSubs()) (*m_media->renderer)->load_subs(**s);
            if (mode == SubsOnly) (*m_media->renderer)->overlay(time(), w, h, w, h, px);
            else (*m_media->renderer)->blend(time(), w, h, w, h, px);
        }
    } catch (const rust::Error &e) {
        m_tab->main()->error(QString::fromUtf8(e.what()));
    }
    return img;
}

void VideoBox::saveFrame(Grab mode) {
    const QImage img = grabFrame(mode);
    if (img.isNull()) return;
    // Aegisub's Path/Screenshot: next to the video (a dummy has no folder: the script's, else home),
    // next to the script (else the video's), or a folder asked for
    const QString script = m_tab->path();
    const QString name = m_path.isEmpty() ? QString("dummy") : QFileInfo(m_path).completeBaseName();
    QString dir = !m_path.isEmpty() ? QFileInfo(m_path).absolutePath()
                  : !script.isEmpty() ? QFileInfo(script).absolutePath()
                                      : QDir::homePath();
    const int where = QSettings().value("video/screenshotPath", 0).toInt();
    if (where == 1 && !script.isEmpty()) dir = QFileInfo(script).absolutePath();
    if (where == 2) {
        dir = QFileDialog::getExistingDirectory(this, tr("Save the frame in"), QSettings().value("video/screenshotDir", dir).toString());
        if (dir.isEmpty()) return;
        QSettings().setValue("video/screenshotDir", dir);
    }
    const QString base = dir + "/" + name;
    QString f;
    for (int n = 1; QFileInfo::exists(f = QString("%1_%2_%3.png").arg(base).arg(n, 3, 10, QChar('0')).arg(m_frame)); ++n) {
    }
    if (img.save(f, "PNG")) m_tab->main()->status(tr("Saved %1").arg(QDir::toNativeSeparators(f)));
    else m_tab->main()->error(tr("Could not save %1").arg(QDir::toNativeSeparators(f)));
}

void VideoBox::openSibling(int dir) {
    if (m_path.isEmpty()) return;
    const QFileInfo fi(m_path);
    QStringList files = fi.dir().entryList(QDir::Files, QDir::Name);
    files.removeIf([&](const QString &f) {
        // a script runs code of whoever wrote it: opened by its name, never met on the way
        return !kVideoExt.contains(QFileInfo(f).suffix().toLower()) ||
               (f != fi.fileName() && fsb::is_media_script(fs::Utf8(fi.dir().filePath(f))));
    });
    const int i = int(files.indexOf(fi.fileName()));
    if (i < 0) return;
    const int j = i + dir;
    if (j < 0 || j >= files.size()) return;
    const QString next = fi.dir().filePath(files[j]);
    // like any other file, with the subtitles in it or named like it offered; full screen asks nothing (Kainote)
    if (isFullScreen() || m_tab->main()->current() != m_tab) m_tab->openVideo(next);
    else m_tab->main()->openFile(next);
}

void VideoBox::wheelEvent(QWheelEvent *e) {
    // the wheel over the control panel changes the volume
    m_volume->setValue(m_volume->value() + m_wheel.take(e->angleDelta().y(), 24));
}
