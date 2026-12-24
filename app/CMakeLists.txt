cmake_minimum_required(VERSION 3.28)
project(fs-editor VERSION 0.1.6 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.8 REQUIRED COMPONENTS Core Gui GuiPrivate Widgets WidgetsPrivate Concurrent Network ShaderTools Svg LinguistTools)
qt_standard_project_setup()

# Rust core + cxx bridge, built by cargo through Corrosion.
include(FetchContent)
FetchContent_Declare(Corrosion
    GIT_REPOSITORY https://github.com/corrosion-rs/corrosion.git
    GIT_TAG 1499b14e4906a2890f5cee1547c8848db261753d # v0.6.1
)
FetchContent_MakeAvailable(Corrosion)

set(FS_CARGO_PROFILE release CACHE STRING "cargo profile for the Rust core (release or gui-dev)")
corrosion_import_crate(MANIFEST_PATH ${CMAKE_CURRENT_SOURCE_DIR}/../Cargo.toml
    CRATES fs-bridge CRATE_TYPES staticlib PROFILE ${FS_CARGO_PROFILE})
set(FS_BRIDGE_INCLUDE_DIR ${CMAKE_BINARY_DIR}/bridge-include)
corrosion_set_env_vars(fs_bridge FS_BRIDGE_INCLUDE_DIR=${FS_BRIDGE_INCLUDE_DIR})

# FFmpeg/libass/BestSource prefix from tools/deps (also read by cargo via .cargo/config.toml).
if(NOT FS_DEPS_DIR)
    set(FS_DEPS_DIR $ENV{FS_DEPS_DIR})
endif()
# CI passes D:\a\... ; backslashes would end up as escapes in cmake_install.cmake
file(TO_CMAKE_PATH "${FS_DEPS_DIR}" FS_DEPS_DIR)
if(NOT FS_DEPS_DIR)
    message(FATAL_ERROR "Set FS_DEPS_DIR to the tools/deps prefix (see docs/BUILDING.md)")
endif()

qt_add_executable(fsed WIN32 MACOSX_BUNDLE
    src/main.cpp
    src/bridge.h
    src/mainwindow.h src/mainwindow_p.h src/mainwindow.cpp
    src/mainwindow_menus.cpp src/mainwindow_filemenu.cpp src/mainwindow_editmenu.cpp
    src/mainwindow_videomenu.cpp src/mainwindow_subsmenu.cpp
    src/mainwindow_files.cpp src/mainwindow_hotkeys.cpp src/mainwindow_bars.cpp
    src/mainwindow_automation.cpp src/mainwindow_corrector.cpp
    src/tabpanel.h src/tabpanel.cpp
    src/grid.h src/grid.cpp
    src/editbox.h src/editbox.cpp
    src/shiftpanel.h src/shiftpanel.cpp
    src/rhiquad.h src/rhiquad.cpp
    src/videobox.h src/videobox.cpp
    src/visualtools.h src/visualtools.cpp
    src/audiobox.h src/audiobox.cpp
    src/dialogutil.h src/dialogutil.cpp
    src/aegisubhotkeys.h src/aegisubhotkeys.cpp
    src/findreplace.h src/findreplace.cpp
    src/selectlines.h src/selectlines.cpp
    src/styleeditor.h src/styleeditor.cpp
    src/stylemanager.h src/stylemanager.cpp
    src/propertiesdialog.h src/propertiesdialog.cpp
    src/historydialog.h src/historydialog.cpp
    src/resampledialog.h src/resampledialog.cpp
    src/fontcollector.h src/fontcollector.cpp
    src/settingsdialog.h src/settingsdialog.cpp
    src/autosavedialog.h src/autosavedialog.cpp
    src/spellcheckdialog.h src/spellcheckdialog.cpp
    src/pasteover.h src/pasteover.cpp
    src/attachmentsdialog.h src/attachmentsdialog.cpp
    src/kanjitimer.h src/kanjitimer.cpp
    src/assistants.h src/assistants.cpp
    src/tagbuttondialog.h src/tagbuttondialog.cpp
    src/automationhost.h src/automationhost.cpp
    src/colorpicker.h src/colorpicker.cpp
    src/theme.h src/theme.cpp
    src/hydra.h src/hydra.cpp
    src/associations.h src/associations.cpp
    src/icons.h src/icons.cpp
    src/updates.h src/updates.cpp
    src/smokemonkey.h src/smokemonkey.cpp
)
qt_add_shaders(fsed "shaders"
    PREFIX "/"
    FILES shaders/quad.vert shaders/texture.frag shaders/chroma.frag shaders/yuv.frag shaders/audio.frag
)
# Polish UI, embedded as :/i18n/fsed_pl.qm; `cmake --build <dir> --target update_translations` refreshes the .ts
qt_add_translations(fsed TS_FILES translations/fsed_pl.ts RESOURCE_PREFIX /i18n NO_GENERATE_PLURALS_TS_FILE
    IMMEDIATE_CALL # deferred, the call breaks on a space in the build path
    LUPDATE_OPTIONS -no-obsolete -locations none)
# Qt's own strings (standard buttons, file dialogs) beside ours: a dev-build or deployed exe has Qt's
# DLLs but no translations folder for QLibraryInfo to find
set(FS_QT_TRANSLATIONS "${QT6_INSTALL_PREFIX}/${QT6_INSTALL_TRANSLATIONS}")
if(EXISTS "${FS_QT_TRANSLATIONS}/qtbase_pl.qm")
    qt_add_resources(fsed "qt_i18n" PREFIX "/i18n" BASE "${FS_QT_TRANSLATIONS}" FILES "${FS_QT_TRANSLATIONS}/qtbase_pl.qm")
endif()
file(GLOB FS_ICONS CONFIGURE_DEPENDS RELATIVE ${CMAKE_CURRENT_SOURCE_DIR} icons/*.svg)
qt_add_resources(fsed "icons" PREFIX "/" FILES ${FS_ICONS})
# The program's own icon, drawn in appicon/fsed.svg (fsed-small.svg for fewer than 32 pixels): the windows
# take the SVGs from the resources, the Windows exe and the macOS bundle carry the .ico and .icns
# tools/appicon.py makes of them.
qt_add_resources(fsed "appicon" PREFIX "/" FILES appicon/fsed.svg appicon/fsed-small.svg)
if(WIN32)
    target_sources(fsed PRIVATE appicon/fsed.rc)
elseif(APPLE)
    target_sources(fsed PRIVATE appicon/fsed.icns)
    set_source_files_properties(appicon/fsed.icns PROPERTIES MACOSX_PACKAGE_LOCATION Resources)
    set_target_properties(fsed PROPERTIES MACOSX_BUNDLE_ICON_FILE fsed.icns)
endif()
target_include_directories(fsed PRIVATE ${FS_BRIDGE_INCLUDE_DIR})
target_link_directories(fsed PRIVATE ${FS_DEPS_DIR}/lib)
# Native libraries the Rust staticlib needs (cargo:rustc-link-lib of fs-media, cpal's audio backend).
# Attached to fs_bridge so they follow libfs_bridge.a on the link line (GNU ld resolves archives left to right).
target_link_libraries(fs_bridge INTERFACE bestsource xxhash avformat avcodec swscale swresample avutil ass)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    target_link_libraries(fs_bridge INTERFACE asound)
elseif(APPLE)
    # shortcut: framework list from cpal's coreaudio backend, not yet linked on a real Mac.
    target_link_libraries(fs_bridge INTERFACE "-framework CoreAudio" "-framework AudioToolbox" "-framework CoreFoundation")
endif()
target_link_libraries(fsed PRIVATE fs_bridge Qt6::Core Qt6::Gui Qt6::GuiPrivate Qt6::Widgets Qt6::WidgetsPrivate Qt6::Concurrent Qt6::Network Qt6::Svg)
# the version the About window shows and the update check compares
target_compile_definitions(fsed PRIVATE FS_VERSION="${PROJECT_VERSION}")
if(MSVC)
    # /MP: MSBuild compiles a project's files one after another without it
    # /wd4702: Qt's private headers draw "unreachable code" from its own qnumeric.h
    target_compile_options(fsed PRIVATE /utf-8 /W4 /permissive- /MP /wd4702)
    # Read once for all the files, most of which include most of Qt Widgets. Not with GCC: the debug
    # information it adds makes the Linux package 4 MB larger.
    target_precompile_headers(fsed PRIVATE <QtConcurrent> <QtWidgets>)
    # LuaJIT's msvcbuild objects ask for the static CRT; the app uses /MD everywhere else.
    target_link_options(fsed PRIVATE /NODEFAULTLIB:LIBCMT)
    target_link_libraries(fsed PRIVATE dbghelp)
else()
    target_compile_options(fsed PRIVATE -Wall -Wextra)
endif()

# Runtime: media DLLs and the bundled automation tree beside the exe.
if(WIN32)
    file(GLOB FS_DEP_DLLS ${FS_DEPS_DIR}/bin/*.dll)
    # built by vcpkg beside the libraries the program loads, and loaded by nothing here: the HarfBuzz
    # add-on libraries (subset, gpu, raster, vector), the Brotli encoder and the pkgconf build tool's library
    list(FILTER FS_DEP_DLLS EXCLUDE REGEX "/(harfbuzz-[a-z]+|brotlienc|pkgconf-[0-9]+)\\.dll$")
    add_custom_command(TARGET fsed POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_if_different ${FS_DEP_DLLS} $<TARGET_FILE_DIR:fsed>
        COMMAND_EXPAND_LISTS)
endif()
add_custom_command(TARGET fsed POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E copy_directory_if_different
        ${CMAKE_CURRENT_SOURCE_DIR}/../crates/fs-automation/automation $<TARGET_FILE_DIR:fsed>/automation)

# Install / package: `cmake --install build-windows --prefix dist` then `cpack`.
if(NOT WIN32 AND NOT APPLE)
    set_target_properties(fsed PROPERTIES INSTALL_RPATH "$ORIGIN/../lib")
endif()
install(TARGETS fsed BUNDLE DESTINATION . RUNTIME DESTINATION bin)
install(DIRECTORY ${CMAKE_CURRENT_SOURCE_DIR}/../crates/fs-automation/automation DESTINATION bin)
install(FILES ${CMAKE_CURRENT_SOURCE_DIR}/../LICENSE ${CMAKE_CURRENT_SOURCE_DIR}/../THIRD_PARTY.md DESTINATION .)
# the licence texts of what the package carries, the files THIRD_PARTY.md names
install(FILES licenses/LGPL-3.0.txt DESTINATION licenses RENAME qt-LGPL-3.0.txt)
install(FILES licenses/GPL-3.0.txt DESTINATION licenses RENAME qt-GPL-3.0.txt) # the LGPL adds to it
install(FILES icons/LICENSE DESTINATION licenses RENAME tabler-icons.txt)
set(fs_vendor ${CMAKE_CURRENT_SOURCE_DIR}/../crates/fs-automation/vendor)
install(FILES ${fs_vendor}/lpeg/LICENSE DESTINATION licenses RENAME lpeg.txt)
install(FILES ${fs_vendor}/luabins/COPYRIGHT DESTINATION licenses RENAME luabins.txt)
install(FILES ${fs_vendor}/luajit/COPYRIGHT DESTINATION licenses RENAME luajit.txt)
file(GLOB fs_ports ${FS_DEPS_DIR}/share/*/copyright)
list(FILTER fs_ports EXCLUDE REGEX "/(vcpkg-[a-z-]+|pkgconf|ffmpeg-bin2c)/copyright$") # build tools
foreach(text IN LISTS fs_ports)
    cmake_path(GET text PARENT_PATH port)
    cmake_path(GET port FILENAME port)
    install(FILES ${text} DESTINATION licenses RENAME ${port}.txt)
endforeach()
set(FS_CRATE_LICENCES "" CACHE FILEPATH "The file tools/licences.py writes: the Rust crates' licence texts")
if(FS_CRATE_LICENCES)
    file(TO_CMAKE_PATH "${FS_CRATE_LICENCES}" fs_crate_licences)
    install(FILES ${fs_crate_licences} DESTINATION licenses RENAME rust-crates.txt)
endif()
# the dictionaries and thesauri tools/dictionaries.py fetches, where the spell checker looks by default
set(FS_DICTIONARIES_DIR "" CACHE PATH "Folder of the Hunspell dictionaries and thesauri a package carries")
if(FS_DICTIONARIES_DIR)
    file(TO_CMAKE_PATH "${FS_DICTIONARIES_DIR}" fs_dictionaries)
    install(DIRECTORY ${fs_dictionaries}/ DESTINATION bin/dictionaries)
endif()
if(WIN32)
    install(FILES ${FS_DEP_DLLS} DESTINATION bin)
    # the Visual C++ runtime, which a Windows without its redistributable package lacks
    set(CMAKE_INSTALL_SYSTEM_RUNTIME_DESTINATION bin)
    set(CMAKE_INSTALL_UCRT_LIBRARIES FALSE) # part of Windows since 10
    include(InstallRequiredSystemLibraries)
elseif(NOT APPLE)
    install(DIRECTORY ${FS_DEPS_DIR}/lib/ DESTINATION lib FILES_MATCHING PATTERN "*.so*"
        PATTERN "libharfbuzz-*" EXCLUDE PATTERN "libbrotlienc*" EXCLUDE PATTERN "libpkgconf*" EXCLUDE)
    # Qt's XCB plugin needs this even on Ubuntu desktops that ship without it.
    # Copy the real library under its soname so ZIP extractors need no symlink support.
    find_library(FS_XCB_CURSOR NAMES libxcb-cursor.so.0)
    if(FS_XCB_CURSOR AND EXISTS "/usr/share/doc/libxcb-cursor0/copyright")
        file(REAL_PATH "${FS_XCB_CURSOR}" fs_cursor_file)
        install(FILES "${fs_cursor_file}" DESTINATION lib RENAME libxcb-cursor.so.0)
        install(FILES /usr/share/doc/libxcb-cursor0/copyright DESTINATION licenses RENAME libxcb-cursor0.txt)
    endif()
endif()
# shortcut: on macOS the vcpkg dylibs are not copied into the bundle yet; add with the macOS package job.
# no opengl32sw.dll: 20 MB for Qt's OpenGL in software, and the views draw with Direct3D
if(WIN32)
    set(fs_deploy_options DEPLOY_TOOL_OPTIONS --no-opengl-sw)
endif()
qt_generate_deploy_app_script(TARGET fsed OUTPUT_SCRIPT FS_DEPLOY_SCRIPT NO_UNSUPPORTED_PLATFORM_ERROR
    ${fs_deploy_options})
install(SCRIPT ${FS_DEPLOY_SCRIPT})
if(NOT WIN32 AND NOT APPLE)
    # Unpackers that skip zip symlinks leave 20-byte text stubs ("libQt6Widgets.so.6: file too short"):
    # each library goes in once as a real file under its versioned link name (the soname), dev links dropped.
    # shortcut: assumes one versioned link per library; the CI package check catches a soname this misses.
    install(CODE [[
        file(GLOB fs_libs LIST_DIRECTORIES false "$ENV{DESTDIR}${CMAKE_INSTALL_PREFIX}/lib/*.so*")
        foreach(link IN LISTS fs_libs)
            if(IS_SYMLINK "${link}")
                file(REAL_PATH "${link}" real)
                file(REMOVE "${link}")
                if(NOT link MATCHES "\\.so$" AND EXISTS "${real}")
                    file(RENAME "${real}" "${link}")
                endif()
            endif()
        endforeach()
    ]])
endif()

set(CPACK_PACKAGE_NAME "FS-Editor")
set(CPACK_PACKAGE_VENDOR "FS Editor contributors")
set(CPACK_RESOURCE_FILE_LICENSE ${CMAKE_CURRENT_SOURCE_DIR}/../LICENSE)
set(CPACK_GENERATOR ZIP)
# FS-Editor-<version>-<os>-<arch>.zip, the names the release job and docs/releases expect
if(WIN32)
    set(fs_pkg_os windows)
elseif(APPLE)
    set(fs_pkg_os macos)
else()
    set(fs_pkg_os linux)
endif()
string(TOLOWER "${CMAKE_SYSTEM_PROCESSOR}" fs_pkg_arch)
if(fs_pkg_arch MATCHES "^(amd64|x86_64|x64)$")
    set(fs_pkg_arch x64)
elseif(fs_pkg_arch MATCHES "^(arm64|aarch64)$")
    set(fs_pkg_arch arm64)
endif()
set(CPACK_PACKAGE_FILE_NAME "${CPACK_PACKAGE_NAME}-${PROJECT_VERSION}-${fs_pkg_os}-${fs_pkg_arch}")
include(CPack)
