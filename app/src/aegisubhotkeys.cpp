#include "aegisubhotkeys.h"

#include <QDir>
#include <QFileInfo>
#include <QHash>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QStandardPaths>

#include <algorithm>

namespace aegisub {
namespace {

// Aegisub's commands and the ones here; those it has and this program does not are left out
const QHash<QString, QStringList> &commands() {
    static const QHash<QString, QStringList> map{
        {"am/manager", {"automationManager"}},
        {"am/meta", {"automationManager"}},
        {"am/reload", {"reloadScripts"}},
        {"am/reload/autoload", {"reloadScripts"}},
        {"app/about", {"about"}},
        {"app/display/audio_subs", {"viewAudioSubs"}},
        {"app/display/full", {"viewAll"}},
        {"app/display/subs", {"viewOnlySubs"}},
        {"app/display/video_subs", {"viewVideoSubs"}},
        {"app/exit", {"exit"}},
        {"app/log", {"showLog"}},
        {"app/new_window", {"newTab"}},
        {"app/options", {"settings"}},
        {"app/toggle/global_hotkeys", {"medusaMode"}},
        {"app/toggle/toolbar", {"toggleToolbar"}},
        {"app/updates", {"checkUpdates"}},
        {"audio/close", {"closeAudio"}},
        {"audio/commit", {"audioCommit", "audioCommitAlt"}},
        {"audio/commit/default", {"audioCommitDefault"}},
        {"audio/commit/next", {"audioCommitNext"}},
        {"audio/commit/stay", {"audioCommitStay"}},
        {"audio/go_to", {"audioGoTo"}},
        {"audio/go_to/end", {"audioGoEnd"}},
        {"audio/go_to/start", {"audioGoStart"}},
        {"audio/karaoke", {"audioKaraoke"}},
        {"audio/open", {"openAudio"}},
        {"audio/open/blank", {"blankAudio"}},
        {"audio/open/noise", {"noiseAudio"}},
        {"audio/open/video", {"audioFromVideo"}},
        {"audio/opt/autocommit", {"audioAutoCommit"}},
        {"audio/opt/autonext", {"audioNextOnCommit"}},
        {"audio/opt/autoscroll", {"audioAutoScroll"}},
        {"audio/opt/spectrum", {"audioSpectrumMode"}},
        {"audio/play/current", {"audioPlay", "audioPlayAlt"}},
        {"audio/play/line", {"audioPlayLine", "audioPlayLineAlt"}},
        {"audio/play/selection", {"audioPlay", "audioPlayAlt"}},
        {"audio/play/selection/after", {"audioAfter500"}},
        {"audio/play/selection/before", {"audioBefore500"}},
        {"audio/play/selection/begin", {"audioFirst500"}},
        {"audio/play/selection/end", {"audioLast500"}},
        {"audio/play/to_end", {"audioToEnd"}},
        {"audio/play/toggle", {"audioPlayToggle"}},
        {"audio/save/clip", {"saveAudioClip"}},
        {"audio/scroll/left", {"audioScrollLeft"}},
        {"audio/scroll/right", {"audioScrollRight"}},
        {"audio/stop", {"audioStop"}},
        {"audio/view/spectrum", {"audioSpectrum"}},
        {"audio/view/waveform", {"audioWaveform"}},
        {"edit/clear", {"editClear"}},
        {"edit/clear/text", {"editClearText"}},
        {"edit/color/outline", {"editColor3"}},
        {"edit/color/primary", {"editColor1"}},
        {"edit/color/secondary", {"editColor2"}},
        {"edit/color/shadow", {"editColor4"}},
        {"edit/find_replace", {"findReplace"}},
        {"edit/font", {"editFont"}},
        {"edit/insert_original", {"editInsertOriginal"}},
        {"edit/line/copy", {"copyLines"}},
        {"edit/line/cut", {"cutLines"}},
        {"edit/line/delete", {"deleteLines"}},
        {"edit/line/duplicate", {"duplicate"}},
        // the names the two splits had in older versions, which Aegisub turns into them too
        {"edit/line/duplicate/shift", {"splitBefore"}},
        {"edit/line/duplicate/shift_back", {"splitAfter"}},
        {"edit/line/join/as_karaoke", {"joinKaraoke"}},
        {"edit/line/join/concatenate", {"joinLines"}},
        {"edit/line/join/keep_first", {"joinKeepFirst"}},
        {"edit/line/paste", {"pasteLines"}},
        {"edit/line/paste/over", {"pasteOver"}},
        {"edit/line/recombine", {"recombine"}},
        {"edit/line/split/after", {"splitAfter"}},
        {"edit/line/split/before", {"splitBefore"}},
        {"edit/line/split/by_karaoke", {"splitKaraoke"}},
        {"edit/line/split/estimate", {"editSplitEstimate"}},
        {"edit/line/split/preserve", {"editSplitPreserve"}},
        {"edit/line/split/video", {"editSplitVideo"}},
        {"edit/redo", {"redo"}},
        {"edit/revert", {"editRevert"}},
        {"edit/style/bold", {"editBold"}},
        {"edit/style/italic", {"editItalic"}},
        {"edit/style/strikeout", {"editStrikeout"}},
        {"edit/style/underline", {"editUnderline"}},
        {"edit/undo", {"undo"}},
        {"grid/line/next", {"nextLine"}},
        {"grid/line/next/create", {"editNextLine"}},
        {"grid/line/prev", {"prevLine"}},
        {"grid/move/down", {"moveLinesDown"}},
        {"grid/move/up", {"moveLinesUp"}},
        {"grid/sort/start", {"sortAll0"}},
        {"grid/sort/start/selected", {"sortSel0"}},
        {"grid/sort/end", {"sortAll1"}},
        {"grid/sort/end/selected", {"sortSel1"}},
        {"grid/sort/style", {"sortAll2"}},
        {"grid/sort/style/selected", {"sortSel2"}},
        {"grid/sort/actor", {"sortAll3"}},
        {"grid/sort/actor/selected", {"sortSel3"}},
        {"grid/sort/effect", {"sortAll4"}},
        {"grid/sort/effect/selected", {"sortSel4"}},
        {"grid/sort/layer", {"sortAll5"}},
        {"grid/sort/layer/selected", {"sortSel5"}},
        {"grid/swap", {"swapLines"}},
        {"grid/tag/cycle_hiding", {"hideTags"}},
        {"grid/tags/hide", {"tagsHide"}},
        {"grid/tags/show", {"tagsShow"}},
        {"grid/tags/simplify", {"tagsSimplify"}},
        {"help/contents", {"help"}},
        {"keyframe/close", {"closeKeyframes"}},
        {"keyframe/open", {"openKeyframes"}},
        {"keyframe/save", {"saveKeyframes"}},
        {"subtitle/attachment", {"attachments"}},
        {"subtitle/close", {"removeSubs"}},
        {"subtitle/find", {"find"}},
        {"subtitle/find/next", {"findNext"}},
        {"subtitle/insert/after", {"insertAfter"}},
        {"subtitle/insert/after/videotime", {"insertAfterVideo"}},
        {"subtitle/insert/before", {"insertBefore"}},
        {"subtitle/insert/before/videotime", {"insertBeforeVideo"}},
        {"subtitle/new", {"newTab"}},
        {"subtitle/open", {"openSubs"}},
        {"subtitle/open/autosave", {"openAutosave"}},
        {"subtitle/open/charset", {"openSubsCharset"}},
        {"subtitle/open/video", {"subsFromVideo"}},
        {"subtitle/properties", {"properties"}},
        {"subtitle/save", {"save"}},
        {"subtitle/save/as", {"saveAs"}},
        {"subtitle/select/all", {"selectAll"}},
        {"subtitle/select/visible", {"selectOnVideo"}},
        {"subtitle/spellcheck", {"spellChecker"}},
        {"time/continuous/end", {"continuousNext"}},
        {"time/continuous/start", {"continuousPrev"}},
        {"time/frame/current", {"shiftToFrame"}},
        {"time/lead/both", {"audioLeadBoth"}},
        {"time/lead/in", {"audioLeadIn"}},
        {"time/lead/out", {"audioLeadOut"}},
        {"time/length/decrease", {"audioShorter", "audioShorterAlt"}},
        {"time/length/decrease/shift", {"audioShorterShift"}},
        {"time/length/increase", {"audioLonger", "audioLongerAlt"}},
        {"time/length/increase/shift", {"audioLongerShift"}},
        // not the "Alt" ones: those go by lines in karaoke too, Aegisub's by syllables
        {"time/next", {"audioNext"}},
        {"time/prev", {"audioPrev"}},
        {"time/shift", {"shiftTimes"}},
        {"time/snap/end_video", {"endFromVideo"}},
        {"time/snap/scene", {"snapScene"}},
        {"time/snap/start_video", {"startFromVideo"}},
        {"time/start/decrease", {"audioStartEarlier"}},
        {"time/start/increase", {"audioStartLater"}},
        {"timecode/close", {"closeTimecodes"}},
        {"timecode/open", {"openTimecodes"}},
        {"timecode/save", {"saveTimecodes"}},
        {"tool/export", {"exportAs"}},
        {"tool/font_collector", {"fontCollector"}},
        {"tool/line/select", {"selectLines"}},
        {"tool/resampleres", {"resample"}},
        {"tool/style/assistant", {"stylingAssistant"}},
        {"tool/style/manager", {"styleManager"}},
        {"tool/styling_assistant/commit", {"styCommit"}},
        {"tool/styling_assistant/preview", {"styPreview"}},
        {"tool/time/kanji", {"kanjiTimer"}},
        {"tool/time/postprocess", {"shiftTimes"}}, // the post-processor is in that panel
        {"tool/translation_assistant", {"translationAssistant"}},
        {"tool/translation_assistant/commit", {"tlCommit"}},
        {"tool/translation_assistant/insert_original", {"tlInsertOriginal"}},
        {"tool/translation_assistant/next", {"tlNext"}},
        {"tool/translation_assistant/prev", {"tlPrev"}},
        {"tool/translation_assistant/preview", {"tlPreview"}},
        {"video/aspect/cinematic", {"videoAspectCinematic"}},
        {"video/aspect/custom", {"videoAspect"}},
        {"video/aspect/default", {"videoAspectDefault"}},
        {"video/aspect/full", {"videoAspectFull"}},
        {"video/aspect/wide", {"videoAspectWide"}},
        {"video/close", {"closeVideo"}},
        {"video/copy_coordinates", {"videoCopyCoords"}},
        {"video/detach", {"detachVideo"}},
        {"video/details", {"videoDetails"}},
        {"video/focus_seek", {"focusSeek"}},
        {"video/frame/copy", {"copyFrameSubs"}},
        {"video/frame/copy/raw", {"copyFrame"}},
        {"video/frame/copy/subs", {"copyFrameSubsOnly"}},
        {"video/frame/next", {"nextFrame"}},
        {"video/frame/next/boundary", {"nextBoundary"}},
        {"video/frame/next/keyframe", {"nextKeyframe"}},
        {"video/frame/next/large", {"nextFrames"}},
        {"video/frame/prev", {"prevFrame"}},
        {"video/frame/prev/boundary", {"prevBoundary"}},
        {"video/frame/prev/keyframe", {"prevKeyframe"}},
        {"video/frame/prev/large", {"prevFrames"}},
        {"video/frame/save", {"saveFrameSubs"}},
        {"video/frame/save/raw", {"saveFrame"}},
        {"video/frame/save/subs", {"saveFrameSubsOnly"}},
        {"video/jump", {"jumpTo"}},
        {"video/jump/end", {"goEnd"}},
        {"video/jump/start", {"goStart"}},
        {"video/open", {"openVideo"}},
        {"video/open/dummy", {"openDummy"}},
        {"video/play", {"playPause", "videoPlay"}},
        {"video/play/line", {"playVideoLine"}},
        {"video/reset_pan", {"resetPan"}},
        {"video/show_overscan", {"showOverscan"}},
        {"video/stop", {"videoStop"}},
        {"video/tool/clip", {"toolRClip"}},
        {"video/tool/cross", {"toolPointer"}},
        {"video/tool/drag", {"toolPos"}},
        {"video/tool/rotate/xy", {"toolRotXY"}},
        {"video/tool/rotate/z", {"toolRotZ"}},
        {"video/tool/scale", {"toolScale"}},
        {"video/tool/vector_clip", {"toolVClip"}},
        // by VisualTools::VecMode
        {"video/tool/vclip/drag", {"vecMode0"}},
        {"video/tool/vclip/line", {"vecMode1"}},
        {"video/tool/vclip/bicubic", {"vecMode2"}},
        {"video/tool/vclip/remove", {"vecMode4"}},
        {"video/tool/vclip/freehand", {"vecMode5"}},
        {"video/tool/vclip/insert", {"vecMode6"}},
        {"video/tool/vclip/convert", {"vecMode7"}},
        {"video/tool/vclip/freehand_smooth", {"vecMode9"}},
        {"video/zoom/50", {"zoom50"}},
        {"video/zoom/100", {"zoom100"}},
        {"video/zoom/200", {"zoom200"}},
        {"video/zoom/in", {"zoomIn"}},
        {"video/zoom/out", {"zoomOut"}},
    };
    return map;
}

// the assistants have commands of their own for what Aegisub binds the common ones to there
const QHash<QString, QStringList> &assistantCommands(bool styling) {
    static const QHash<QString, QStringList> sty{{"audio/play/selection", {"styPlayAudio"}},
                                                 {"video/play/line", {"styPlayVideo"}},
                                                 {"grid/line/next", {"styNext"}},
                                                 {"grid/line/prev", {"styPrev"}}};
    static const QHash<QString, QStringList> tl{{"audio/play/selection", {"tlPlayAudio"}},
                                                {"video/play/line", {"tlPlayVideo"}},
                                                {"grid/line/next", {"tlNext"}},
                                                {"grid/line/prev", {"tlPrev"}}};
    return styling ? sty : tl;
}

// Aegisub's keycode_name, in lower case; a character stands for itself
int namedKey(const QString &name) {
    static const QHash<QString, int> keys{
        {"backspace", Qt::Key_Backspace}, {"tab", Qt::Key_Tab},           {"enter", Qt::Key_Return},
        {"escape", Qt::Key_Escape},       {"space", Qt::Key_Space},       {"delete", Qt::Key_Delete},
        {"pause", Qt::Key_Pause},         {"end", Qt::Key_End},           {"home", Qt::Key_Home},
        {"left", Qt::Key_Left},           {"up", Qt::Key_Up},             {"right", Qt::Key_Right},
        {"down", Qt::Key_Down},           {"print", Qt::Key_Print},       {"insert", Qt::Key_Insert},
        {"asterisk", Qt::Key_Asterisk},   {"plus", Qt::Key_Plus},         {"hyphen", Qt::Key_Minus},
        {"period", Qt::Key_Period},       {"slash", Qt::Key_Slash},       {"num_lock", Qt::Key_NumLock},
        {"scroll_lock", Qt::Key_ScrollLock}, {"pageup", Qt::Key_PageUp},  {"pagedown", Qt::Key_PageDown},
    };
    if (const auto it = keys.constFind(name); it != keys.cend()) return *it;
    if (name.size() > 1 && name[0] == 'f') {
        bool ok = false;
        const int n = name.mid(1).toInt(&ok);
        if (ok && n >= 1 && n <= 24) return Qt::Key_F1 + n - 1;
    }
    // Qt's codes of the characters are those of ASCII, with the letters as capitals
    if (name.size() == 1 && name[0] > u' ' && name[0] < u'\x7f') return name[0].toUpper().unicode();
    return 0;
}

int keypadKey(const QString &name) { // without its "kp_"
    static const QHash<QString, int> keys{
        {"enter", Qt::Key_Enter},       {"begin", Qt::Key_Clear},    {"equal", Qt::Key_Equal},
        {"multiply", Qt::Key_Asterisk}, {"add", Qt::Key_Plus},       {"subtract", Qt::Key_Minus},
        {"decimal", Qt::Key_Period},    {"divide", Qt::Key_Slash},
    };
    if (const auto it = keys.constFind(name); it != keys.cend()) return *it;
    return namedKey(name);
}

} // namespace

std::vector<Hotkey> readHotkeys(const QByteArray &json) {
    std::vector<Hotkey> out;
    const QJsonObject root = QJsonDocument::fromJson(json).object();
    for (auto context = root.begin(); context != root.end(); ++context) {
        const QJsonObject of = context->toObject();
        for (auto command = of.begin(); command != of.end(); ++command)
            for (const QJsonValue &v : command->toArray()) {
                QString key = v.toString();
                if (v.isObject()) { // before 3.1: {"modifiers": ["Ctrl"], "key": "Z"}
                    for (const QJsonValue &m : v["modifiers"].toArray()) key += m.toString() + '-';
                    key += v["key"].toString();
                }
                if (!key.isEmpty()) out.push_back({context.key(), command.key(), key});
            }
    }
    return out;
}

QKeySequence keySequence(const QString &key) {
    QString name = key.toLower();
    Qt::KeyboardModifiers mods;
    for (bool more = true; more;) {
        more = false;
        for (const auto &[text, mod] : {std::pair{"ctrl-", Qt::ControlModifier}, std::pair{"alt-", Qt::AltModifier},
                                        std::pair{"shift-", Qt::ShiftModifier}})
            if (const QString prefix = QString::fromLatin1(text); name.startsWith(prefix)) {
                name.remove(0, prefix.size());
                mods |= mod;
                more = true;
            }
    }
    int code;
    if (name.startsWith("kp_")) {
        code = keypadKey(name.mid(3));
        mods |= Qt::KeypadModifier;
    } else {
        code = namedKey(name);
    }
    return code ? QKeySequence(QKeyCombination(mods, Qt::Key(code))) : QKeySequence();
}

QStringList commandsFor(const QString &context, const QString &command) {
    const bool styling = context == "Styling Assistant";
    if (styling || context == "Translation Assistant")
        if (const auto &own = assistantCommands(styling); own.contains(command)) return own[command];
    return commands().value(command);
}

QString hotkeyFile() {
#ifdef Q_OS_WIN
    const QStringList folders{QDir::fromNativeSeparators(qEnvironmentVariable("APPDATA")) + "/Aegisub"};
#else
    const QStringList folders{QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation) + "/aegisub",
                              QDir::homePath() + "/.aegisub"};
#endif
    for (const QString &f : folders)
        if (QFileInfo::exists(f + "/hotkey.json")) return f + "/hotkey.json";
    for (const QString &f : folders)
        if (QFileInfo::exists(f)) return f;
    return QDir::homePath();
}

} // namespace aegisub
