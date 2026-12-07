// SPDX-License-Identifier: GPL-3.0-or-later
import QtQuick
import org.kde.kirigami as Kirigami

Kirigami.ApplicationWindow {
    id: root

    property bool trayActive: false
    property string smokePage: ""
    property bool smokeArmed: false
    property bool smokeDone: false

    title: i18nc("@title:window", "WhatsApp-Plasma")
    visible: false

    pageStack.initialPage: Kirigami.Page {
        title: i18nc("@title", "WhatsApp-Plasma")
    }

    function smokeReport() {
        if (smokeDone)
            return;
        smokeDone = true;
        console.info("SMOKE: window shown " + width + "x" + height);
        Qt.quit();
    }

    onFrameSwapped: {
        if (smokeArmed && smokePage === "")
            smokeReport();
    }

    Component.onCompleted: {
        const args = Qt.application.arguments;
        for (let i = 0; i < args.length; ++i) {
            if (args[i] === "--smoke")
                smokeArmed = true;
            else if (args[i].startsWith("--smoke-page=")) {
                smokeArmed = true;
                smokePage = args[i].substring("--smoke-page=".length);
            }
        }
        Qt.callLater(() => {
            root.show();
            if (smokePage !== "") {
                let page = null;
                try {
                    const comp = Qt.createComponent(Qt.resolvedUrl(smokePage + ".qml"));
                    const obj = comp.status === Component.Ready ? comp.createObject(pageStack) : null;
                    page = obj ? pageStack.push(obj) : null;
                } catch (e) {
                    page = null;
                }
                if (!page) {
                    console.info("SMOKE: page failed " + smokePage);
                    Qt.exit(1);
                    return;
                }
                Qt.callLater(smokeReport);
            }
        });
    }
}
