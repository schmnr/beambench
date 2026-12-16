# Mecpow USB presets

Version 1 covers the stock flatbed machines below and the named extensions,
with GRBL 1.1-compatible USB firmware. Sources reviewed December 16, 2026.
Physical testing in Beam Bench is pending.

## Controller and accessories

The [manufacturer's manual index and USB troubleshooting](https://mecpow.com/pages/faq)
and the model guides below describe serial setup. Use 115200 baud, front-left
origin, dynamic power (M4) and a 0–1000 scale. Confirm laser mode ($32=1)
and the controller's maximum ($30). A detected maximum takes precedence.
The profiles use buffered transfer, no custom job header or footer, no
automatic homing and no pump delay.

The X4 22W, X4 Pro 22W and both X5 profiles use M7/M9 on layers requesting
air. Check that the pump is connected and configured first. All other new
profiles omit air commands, including the X4 Pro 40W with its different
head. The presence of an air hose or limit switches alone is insufficient
to enable optional commands.

## Machines

Each module and extension has a separate preset. Dimensions are **X × Y**
in mm and profile speed limits are in mm/min. Page numbers refer to PDF pages.

| Model | X × Y | Speed | Evidence and scope |
| --- | --- | --- | --- |
| M1 3.5W, 5W | 100 × 100 | 10,000 | [Diode models](https://mecpow.com/products/mecpow-m1-laser-engraver) and [M1 manual](https://manualsfile.com/product/k6916b46f472.html) cover USB and front-left setup. The [power diagram](https://manuals.plus/wp-content/uploads/2026/04/MECPOW-M1-Laser-Engraver-fig-16.png) shows M4 and S400 at 40%, establishing S1000 at full scale. Excludes the optional infrared module. |
| X3 5W, X3 Pro 10W | 400 × 410 | 10,000 | [X3 series manual, pp. 8, 21–23](https://drive.google.com/file/d/1Drx5FfF0M_dabeh5k8tlxfl0siveOK7Q/view). The [listing](https://mecpow.com/products/mecpow-x3-5w-laser-engraver) gives 410 × 400. The setup wizard explicitly labels X as 400 and Y as 410, consistent with the Y kit below. |
| X3S 7W, 12W | 360 × 360 | 10,000 | [7W](https://mecpow.com/products/mecpow-x3s-7w-laser-engraver) and [12W](https://mecpow.com/products/mecpow-x3s-12w-laser-engraver) specifications and FAQs give mm/min, 115200, M4 and S1000. [X3S setup](https://manuals.plus/m/d706b8ada43afa0d7405cf6e73a4620e3268f1b342194030e5fc6019018a2206) gives front-left origin. |
| X4 22W | 410 × 400 | 22,000 | [Model](https://mecpow.com/products/x4-22w-powerful-laser-engraver) and [X4 manual, pp. 14–17](https://drive.google.com/file/d/1O2YAV45qL9d-JZxbM8o5WCr86xPfIUhP/view). |
| X4 Pro 22W | 410 × 400 | 22,000 | [Model](https://mecpow.com/products/mecpow-x4-pro-22w-laser-engraving-machine) and [X4 Pro manual, pp. 7, 18–21](https://drive.google.com/file/d/10XD8v6vjuQtfJ1Sh9yooOLcdJeM2Ihje/view). |
| X4 Pro 40W | 400 × 398 | 30,000 | [40W specifications](https://mecpow.com/products/mecpow-x4-pro-40w-laser-engraving-machine). Mecpow lists the 40W on the shared X4 V1.1.14 firmware above. Uses that family's USB defaults with the 40W workspace. The preset does not change head power modes. |
| X5 22W, X5 Pro 33W | 600 × 600 | 28,000 | [Combined manual, pp. 8, 21–25](https://drive.google.com/file/d/1Ccnuz3Y5qLaPjzvKOR63qYxOLJJ4Vy7k/view) specifies both wattages on the same size frame. |
| X3 5W or X3 Pro 10W with EX3 | 400 × 750 | 10,000 | [EX3 Y-axis kit](https://mecpow.com/products/ex3-y-axis-extension-kit). |
| X3S 7W or 12W Extended | 360 × 730 | 10,000 | Both X3S listings above specify the Y-axis extension. |

Only select **Extended** after fitting and configuring the matching kit.
These presets change the workspace and retain the corresponding base
machine's control settings. They do not write firmware travel parameters.

Software tests exercise profile application, workspace placement, vector
and raster power output and air commands with air enabled and disabled.
Use **Share machine test results** to report USB connection, motion, job
completion and any fitted pump on a physical machine.
