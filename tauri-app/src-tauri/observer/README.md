# Windows recording helper

Build on x64 Windows from this folder in a Visual Studio x64 developer prompt with C++/WinRT and the Windows SDK installed.

    cl /nologo /EHsc /std:c++20 /O2 /MT /FeBeamBench-Observe.exe observe.cpp advapi32.lib shell32.lib windowsapp.lib ws2_32.lib ole32.lib
    cl /nologo /EHsc /std:c++20 /O2 /MT observer_test.cpp advapi32.lib shell32.lib windowsapp.lib ws2_32.lib ole32.lib
    observer_test.exe
    python check_local.py

The Python test creates two local sockets and a temporary folder and needs one UAC approval. Keep BeamBench-Observe.exe beside the desktop executable. The hosted Windows workflow builds and signs the helper before packaging the desktop application.

The parent receives one target on stdin. Only a random mapping ID goes in the elevated worker command line. The worker reads a bounded numeric selector and observes a transient Windows kernel provider. Events from unrelated devices may reach the callback. Only matches contribute to counters. No ETL is written. The helper emits READY then one JSON record, or exits with a failure code. The samples field holds up to 16 examples. Elapsed time is the requested recording window in milliseconds. Endpoint bit 7 indicates incoming traffic, bit 0 distinguishes UDP from TCP. For Bluetooth and file samples, the field instead indicates connected or modified (1) versus disconnected or created (0). The UI converts these codes to explicit fields for review.

Network support covers private IPv4, link-local and loopback. Serial parsing uses x64 Windows Kernel-File versions 0 and 1 and requires a matching device open during recording. USB serial can use the existing USB recorder instead. Neither interface reads payloads. Bluetooth uses paired AssociationEndpoint state. File polling compares immediate directory entries every 150 ms. A dedicated folder avoids including unrelated changes. These observations cannot establish protocol compatibility.
