#include "attachmentsdialog.h"

#include "tabpanel.h"

#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QHeaderView>
#include <QLabel>
#include <QLocale>
#include <QMessageBox>
#include <QPushButton>
#include <QTreeWidget>
#include <QVBoxLayout>

AttachmentsDialog::AttachmentsDialog(QWidget *parent, TabPanel *tab) : QDialog(parent), m_tab(tab) {
    setWindowTitle(tr("Attachment list"));
    resize(520, 340);
    auto *v = new QVBoxLayout(this);
    m_list = new QTreeWidget(this);
    m_list->setHeaderLabels({tr("Attachment name"), tr("Size"), tr("Group")});
    m_list->setRootIsDecorated(false);
    m_list->setSelectionMode(QAbstractItemView::ExtendedSelection);
    m_list->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    v->addWidget(m_list);
    m_empty = new QLabel(tr("No attachments. Attach a font or a graphic to keep it in the subtitle file."), m_list->viewport());
    m_empty->setAlignment(Qt::AlignCenter);
    m_empty->setWordWrap(true);
    m_empty->setForegroundRole(QPalette::PlaceholderText);
    m_empty->setAttribute(Qt::WA_TransparentForMouseEvents);
    (new QVBoxLayout(m_list->viewport()))->addWidget(m_empty);
    auto *h = new QHBoxLayout;
    auto button = [&](const QString &text, auto fn) {
        auto *b = new QPushButton(text, this);
        b->setAutoDefault(false); // Enter in the list attaches nothing
        connect(b, &QPushButton::clicked, this, fn);
        h->addWidget(b);
        return b;
    };
    auto attach = [this](bool font) {
        const QStringList files = QFileDialog::getOpenFileNames(
            this, font ? tr("Attach font") : tr("Attach graphics"), QFileInfo(m_tab->path()).absolutePath(),
            font ? tr("Fonts (*.ttf *.otf *.ttc *.pfb *.pfm)") : tr("Graphics (*.bmp *.gif *.jpg *.jpeg *.ico *.wmf *.png)"));
        for (const QString &f : files) {
            try {
                m_tab->s().attach_file(font, fs::Utf8(f));
            } catch (const std::exception &e) {
                QMessageBox::warning(this, windowTitle(), QString::fromUtf8(e.what()));
            }
        }
        m_tab->changed();
        refresh();
    };
    button(tr("Attach font"), [attach] { attach(true); });
    button(tr("Attach graphics"), [attach] { attach(false); });
    auto *extract = button(tr("Extract"), [this] {
        const auto items = m_list->selectedItems();
        if (items.isEmpty()) return;
        auto save = [this](QTreeWidgetItem *it, const QString &path) {
            try {
                m_tab->s().extract_attachment(it->data(0, Qt::UserRole).toBool(), fs::Utf8(it->text(0)), fs::Utf8(path));
            } catch (const std::exception &e) {
                QMessageBox::warning(this, windowTitle(), QString::fromUtf8(e.what()));
            }
        };
        const QString base = QFileInfo(m_tab->path()).absolutePath();
        // empty for a name that would lead out of the folder: the script chooses the names
        const auto fileName = [](QTreeWidgetItem *it) { return fs::q(fsb::attachment_file_name(fs::Utf8(it->text(0)))); };
        if (items.size() == 1) {
            const QString name = fileName(items[0]);
            const QString f = QFileDialog::getSaveFileName(this, tr("Extract"),
                                                           base + "/" + (name.isEmpty() ? QString("attachment") : name));
            if (!f.isEmpty()) save(items[0], f);
        } else {
            const QString dir = QFileDialog::getExistingDirectory(this, tr("Extract to folder"), base);
            if (dir.isEmpty()) return;
            QStringList unsafe;
            for (auto *it : items) {
                const QString name = fileName(it), path = dir + "/" + name;
                if (name.isEmpty()) {
                    unsafe << it->text(0);
                    continue;
                }
                if (QFileInfo::exists(path)) {
                    const auto r = QMessageBox::warning(
                        this, tr("Replace existing file?"),
                        tr("The file \"%1\" already exists. Do you want to replace it?").arg(QDir::toNativeSeparators(path)),
                        QMessageBox::Yes | QMessageBox::No | QMessageBox::Cancel, QMessageBox::No);
                    if (r == QMessageBox::Cancel) break;
                    if (r != QMessageBox::Yes) continue;
                }
                save(it, path);
            }
            if (!unsafe.isEmpty())
                QMessageBox::warning(this, tr("Attachment not extracted"),
                                     tr("Not extracted, because the name is not safe as a file name. Extract each one alone "
                                        "to name its file yourself.\n\n%1")
                                         .arg(unsafe.join('\n')));
        }
    });
    auto *remove = button(tr("Delete"), [this] {
        for (auto *it : m_list->selectedItems())
            m_tab->s().remove_attachment(it->data(0, Qt::UserRole).toBool(), fs::Utf8(it->text(0)));
        m_tab->changed();
        refresh();
    });
    h->addStretch();
    button(tr("Close"), [this] { accept(); });
    v->addLayout(h);
    auto sync = [this, extract, remove] {
        const bool any = !m_list->selectedItems().isEmpty();
        extract->setEnabled(any);
        remove->setEnabled(any);
    };
    connect(m_list, &QTreeWidget::itemSelectionChanged, this, sync);
    refresh();
    sync();
}

void AttachmentsDialog::refresh() {
    m_list->clear();
    for (const auto &a : m_tab->s().attachments()) {
        auto *it = new QTreeWidgetItem(m_list, {fs::q(a.name), QLocale().formattedDataSize(qint64(a.size)),
                                                a.font ? tr("Fonts") : tr("Graphics")});
        it->setData(0, Qt::UserRole, a.font);
    }
    m_empty->setVisible(m_list->topLevelItemCount() == 0);
}
