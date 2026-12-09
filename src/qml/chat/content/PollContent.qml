// SPDX-License-Identifier: GPL-3.0-or-later
// Poll bubble (WhatsApp poll idiom on Kaidan bubble structure): the
// question plus one row per option with a tally bar behind it.
// Totals come from the `richData` model role (`options`, `counts`,
// `total`). Vote sends are scoped out (M-I4 backlog: no session
// wrapper/command exists yet), so the option rows stay honestly
// disabled with a "Not available yet" tooltip instead of dead clicks;
// `voteRequested` remains for the send lot.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: root

    property string question: ""
    // Option labels (`richData.options`).
    property var options: []
    // Per-option vote counts (`richData.counts`, same order).
    property var counts: []
    // All ballots cast, sealed ones included (`richData.total`).
    property int totalVotes: 0
    // Index of our own latest ballot, -1 while we never voted. The vote
    // send lot owns our identity, so this stays -1 until it lands.
    property int myVote: -1

    signal voteRequested(int index)

    function countAt(index) {
        return (index >= 0 && index < root.counts.length) ? root.counts[index] : 0;
    }

    spacing: Kirigami.Units.smallSpacing

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        font.weight: Font.Medium
        text: root.question !== "" ? root.question : i18nc("@info", "Poll")
    }

    Repeater {
        model: root.options

        delegate: QQC2.Button {
            required property var modelData
            required property int index

            Layout.fillWidth: true
            text: " "
            enabled: false
            Accessible.name: root.myVote === index ? i18nc("@info:accessibility", "Voted for %1", String(modelData)) : i18nc("@info:accessibility", "Vote for %1", String(modelData))
            QQC2.ToolTip.text: i18nc("@info:tooltip", "Not available yet")
            QQC2.ToolTip.visible: hovered
            onClicked: root.voteRequested(index)

            background: Rectangle {
                radius: Kirigami.Units.smallSpacing
                color: Kirigami.Theme.alternateBackgroundColor

                // Tally bar (fraction of the leading option, WA idiom).
                Rectangle {
                    width: {
                        const top = Math.max.apply(null, root.counts.length > 0 ? root.counts : [0]);
                        if (top <= 0)
                            return 0;
                        return parent.width * root.countAt(index) / top;
                    }
                    height: parent.height
                    radius: parent.radius
                    color: root.myVote === index ? Kirigami.Theme.highlightColor : Kirigami.Theme.hoverColor
                    opacity: root.myVote === index ? 0.35 : 1.0
                }
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    visible: root.myVote === index
                    font.weight: Font.Bold
                    color: Kirigami.Theme.highlightColor
                    text: "✓"
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    wrapMode: Text.Wrap
                    maximumLineCount: 2
                    text: String(modelData)
                }

                QQC2.Label {
                    visible: root.totalVotes > 0
                    font: Kirigami.Theme.smallFont
                    color: Kirigami.Theme.disabledTextColor
                    text: String(root.countAt(index))
                }
            }
        }
    }

    QQC2.Label {
        Layout.fillWidth: true
        horizontalAlignment: Text.AlignRight
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
        text: root.totalVotes === 1 ? i18nc("@info", "1 vote") : i18nc("@info", "%1 votes", root.totalVotes)
    }
}
