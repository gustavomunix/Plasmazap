// SPDX-License-Identifier: GPL-3.0-or-later
// Business profile + catalog (Task 34, display-only): Kaidan
// DetailsHeader structure (centered avatar at `gridUnit * 8`, heading,
// description) over the `BusinessModel` profile properties, then the
// cached catalog products as list rows. Set `businessJid` to load a
// business; empty shows the placeholder. Own-business edit is a later
// wave (no business-account onboarding here).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.whatsapp_plasma.WhatsAppPlasma

import "../elements" as Elements

Kirigami.ScrollablePage {
    id: page

    title: i18nc("@title", "Business")

    // Business to display; the shell/probe sets it from a chat JID.
    property string businessJid: ""

    function loadBusiness(jid) {
        if (jid === "")
            return;
        businessModel.fetchProfile(jid);
        businessModel.fetchCatalog(jid, "");
    }

    Component.onCompleted: page.loadBusiness(page.businessJid)
    onBusinessJidChanged: page.loadBusiness(page.businessJid)

    BusinessModel {
        id: businessModel
    }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        // Cover banner (Kaidan details-header idiom: full-width image
        // above the centered identity block).
        Image {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 6
            Layout.bottomMargin: -Kirigami.Units.largeSpacing
            fillMode: Image.PreserveAspectCrop
            source: businessModel.profile_cover_url
            visible: businessModel.profile_cover_url !== ""
        }

        Elements.Avatar {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 8
            Layout.preferredHeight: Kirigami.Units.gridUnit * 8
            avatarUrl: businessModel.profile_avatar_url
            displayName: businessModel.profile_name
            visible: businessModel.profile_name !== ""
        }

        Kirigami.Heading {
            Layout.alignment: Qt.AlignHCenter
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            level: 2
            text: businessModel.profile_name
            visible: businessModel.profile_name !== ""
        }

        QQC2.Label {
            Layout.alignment: Qt.AlignHCenter
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: Kirigami.Theme.disabledTextColor
            text: businessModel.profile_description
            visible: businessModel.profile_description !== ""
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing * 2
            icon.name: "office-report"
            text: i18nc("@info", "No business selected")
            explanation: i18nc("@info", "Open a business chat to view its profile and catalog here.")
            visible: businessModel.profile_name === ""
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            level: 3
            text: i18nc("@title", "Catalog")
            visible: page.businessJid !== ""
        }

        ListView {
            Layout.fillWidth: true
            Layout.preferredHeight: contentHeight
            model: businessModel
            interactive: false

            delegate: QQC2.ItemDelegate {
                required property var model
                required property int index

                width: ListView.view.width
                height: visible ? implicitHeight : 0
                visible: model.title !== undefined && model.title !== ""

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    Image {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 3
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 3
                        fillMode: Image.PreserveAspectFit
                        source: model.imageUrl ?? ""
                        visible: (model.imageUrl ?? "") !== ""
                    }

                    Kirigami.Icon {
                        Layout.preferredWidth: Kirigami.Units.iconSizes.large
                        Layout.preferredHeight: Kirigami.Units.iconSizes.large
                        source: "amarok_cart_view"
                        visible: (model.imageUrl ?? "") === ""
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing / 2

                        Kirigami.Heading {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            level: 4
                            text: model.title ?? ""
                        }

                        QQC2.Label {
                            font: Kirigami.Theme.smallFont
                            color: Kirigami.Theme.disabledTextColor
                            text: model.priceText ?? ""
                            visible: (model.priceText ?? "") !== ""
                        }
                    }
                }
            }
        }
    }
}
