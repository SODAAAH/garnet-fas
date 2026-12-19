from __future__ import annotations

import sys
from PySide6.QtWidgets import QApplication
from garnet_perf_lab.main_window import PerfLabMainWindow


def main() -> int:
    app = QApplication(sys.argv)
    app.setApplicationName("Garnet FAS Performance Lab")
    win = PerfLabMainWindow()
    win.show()
    return app.exec()


if __name__ == "__main__":
    raise SystemExit(main())
