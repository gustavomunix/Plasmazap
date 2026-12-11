// SPDX-License-Identifier: GPL-3.0-or-later
// T59/W18: appearance — font zoom (11–24 effective px, persisted via
// AppController settings_kv) over the KDE theme. No theme picker is
// promised: colors follow the KDE color scheme (incl. high-contrast
// schemes) through Kirigami.Theme roles only. RTL locales (ar/he)
// are delegated to Qt/Kirigami layout mirroring; no app-level RTL
// code exists to break.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import io.github.whatsapp_plasma.WhatsAppPlasma

FormCard.FormCardPage {
    id: page

    title: i18nc("@title", "Appearance")

    // Effective pixel size mirrors bridge font_pixel_size_for_zoom:
    // round(base * pct/100) clamped 11–24.
    function effectivePixelSize(percent) {
        const base = Kirigami.Theme.defaultFont.pixelSize || 13;
        const scaled = Math.round(base * percent / 100);
        return Math.max(11, Math.min(24, scaled));
    }

    readonly property int zoomPercent: AppController.font_zoom_percent ?? 100

    FormCard.FormHeader {
        title: i18nc("@title:group", "Text size")
    }

    FormCard.FormCard {
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: i18nc("@info", "Font zoom: %1% (%2 px)", page.zoomPercent, page.effectivePixelSize(page.zoomPercent))
            }

            QQC2.Slider {
                id: zoomSlider
                objectName: "fontZoomSlider"
                Layout.fillWidth: true
                from: 50
                to: 200
                stepSize: 5
                value: page.zoomPercent
                Accessible.name: i18nc("@info:accessibility", "Font zoom")
                onMoved: {
                    const v = Math.round(value);
                    if (typeof AppController.applyFontZoomPercent === "function")
                        AppController.applyFontZoomPercent(v);
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.pixelSize: page.effectivePixelSize(page.zoomPercent)
                text: i18nc("@info", "Preview — the quick brown fox")
            }
        }
    }

    FormCard.FormHeader {
        title: i18nc("@title:group", "Colors")
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: i18nc("@label", "Color scheme")
            description: i18nc("@info", "Colors and high contrast follow your KDE color scheme")
        }
    }
}
