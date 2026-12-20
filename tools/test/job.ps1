# A Windows job object for a test run: every program the script starts - and what those start - is in the job,
# and Windows closes them all when this PowerShell process ends, also after an error or Ctrl+C.
# Dot-source it before starting anything:  . (Join-Path $PSScriptRoot 'job.ps1')
#
# It is only used when this PowerShell was started to run a script (powershell -File x.ps1): in an interactive
# shell the job would also hold everything the user starts later, so there Stop-Started (called at the end of a
# script) stops this script's programs instead - only those below this process whose exe is in the tested folder.

if (-not ('TestJob' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class TestJob {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateJobObject(IntPtr sa, string name);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint len);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool QueryInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint len, IntPtr retLen);
    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct IO_COUNTERS {
        public ulong ReadOperationCount, WriteOperationCount, OtherOperationCount, ReadTransferCount, WriteTransferCount, OtherTransferCount;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }
    const int JobObjectExtendedLimitInformation = 9;
    const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000;

    // Puts this very process in a new job that kills the whole tree when the last handle to it closes (when this
    // process ends). Returns the handle - keep it for the life of the process - or IntPtr.Zero.
    public static IntPtr KillOnClose() {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) return IntPtr.Zero;
        var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        int len = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
        IntPtr p = Marshal.AllocHGlobal(len);
        bool ok;
        try { Marshal.StructureToPtr(info, p, false); ok = SetInformationJobObject(job, JobObjectExtendedLimitInformation, p, (uint)len); }
        finally { Marshal.FreeHGlobal(p); }
        if (!ok) return IntPtr.Zero;
        if (!AssignProcessToJobObject(job, GetCurrentProcess())) return IntPtr.Zero;
        return job;
    }

    // The process ids in the job (JobObjectBasicProcessIdList: two uints, then the id array, pointer aligned).
    public static uint[] ProcessIds(IntPtr job, int max = 1024) {
        int size = 8 + max * IntPtr.Size;
        IntPtr p = Marshal.AllocHGlobal(size);
        try {
            if (!QueryInformationJobObject(job, 3, p, (uint)size, IntPtr.Zero)) return new uint[0];
            int n = Marshal.ReadInt32(p, 4);
            var ids = new uint[n];
            for (int i = 0; i < n; i++) ids[i] = (uint)Marshal.ReadIntPtr(p, 8 + i * IntPtr.Size).ToInt64();
            return ids;
        } finally { Marshal.FreeHGlobal(p); }
    }

    // process id -> parent process id, from one toolhelp snapshot
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32FirstW(IntPtr snap, ref PROCESSENTRY32W pe);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32NextW(IntPtr snap, ref PROCESSENTRY32W pe);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct PROCESSENTRY32W { public uint dwSize; public uint cntUsage; public uint th32ProcessID; public IntPtr th32DefaultHeapID; public uint th32ModuleID; public uint cntThreads; public uint th32ParentProcessID; public int pcPriClassBase; public uint dwFlags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string szExeFile; }
    public static Dictionary<uint, uint> Parents() {
        var map = new Dictionary<uint, uint>();
        IntPtr snap = CreateToolhelp32Snapshot(0x00000002, 0);
        if (snap == new IntPtr(-1)) return map;
        try {
            var pe = new PROCESSENTRY32W(); pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
            if (Process32FirstW(snap, ref pe)) {
                do { map[pe.th32ProcessID] = pe.th32ParentProcessID; } while (Process32NextW(snap, ref pe));
            }
        } finally { CloseHandle(snap); }
        return map;
    }
}
'@
}

# The command line split into arguments, quotes taken off: "-File" inside a quoted path is not an argument of its own.
function Get-CmdLineTokens([string]$line) {
    $tokens = New-Object System.Collections.Generic.List[string]
    $cur = New-Object System.Text.StringBuilder; $inQuote = $false; $has = $false
    foreach ($ch in $line.ToCharArray()) {
        if ($ch -eq '"') { $inQuote = -not $inQuote; $has = $true; continue }
        if (-not $inQuote -and ($ch -eq ' ' -or $ch -eq "`t")) {
            if ($has) { $tokens.Add($cur.ToString()); [void]$cur.Clear(); $has = $false }
            continue
        }
        [void]$cur.Append($ch); $has = $true
    }
    if ($has) { $tokens.Add($cur.ToString()) }
    return $tokens.ToArray()
}

# True when this PowerShell was started to run a script (powershell -File x.ps1), not as the user's shell.
function Test-ScriptHost {
    if ($host.Name -like '*ISE*') { return $false }
    $file = $false; $noExit = $false; $command = $false
    foreach ($t in @(Get-CmdLineTokens ([Environment]::CommandLine))) {
        if ([string]::Equals($t, '-File', [StringComparison]::OrdinalIgnoreCase)) { $file = $true }
        if ([string]::Equals($t, '-NoExit', [StringComparison]::OrdinalIgnoreCase)) { $noExit = $true }
        if ([string]::Equals($t, '-Command', [StringComparison]::OrdinalIgnoreCase)) { $command = $true }
    }
    return ($file -and -not $noExit -and -not $command)
}

$script:testJob = [IntPtr]::Zero
if (Test-ScriptHost) {
    $script:testJob = [TestJob]::KillOnClose()
    if ($script:testJob -eq [IntPtr]::Zero) { Write-Host '  note  no job object could be made: the programs this script started are not closed automatically' -ForegroundColor Yellow }
}

# The programs a test starts must never read or write your real settings and gallery state. A script that names its own
# files overrides these; one that forgets (or starts a second program) falls back to this scratch folder.
$script:defaultState = Join-Path ([IO.Path]::GetTempPath()) "nv_test_defaults_$PID"
New-Item -ItemType Directory -Force $script:defaultState | Out-Null
if (-not $env:NUVIEWER_SETTINGS) { $env:NUVIEWER_SETTINGS = Join-Path $script:defaultState 'settings.ini' }
if (-not $env:NUGALLERY_STATE) { $env:NUGALLERY_STATE = Join-Path $script:defaultState 'gallery.ini' }

# Stops the programs this script started and what those started. Only processes below this one (in the job, or with
# this process as an ancestor) whose exe is in the tested program folder are touched: never anything by name alone.
# Call it between parts of a script (a leftover could be taken for a fresh window) and at its end.
function Stop-Started {
    param([string]$Folder = '')
    if (-not $Folder) {
        if ($script:Exe) { $Folder = Split-Path -Parent $script:Exe }
        elseif ($Exe) { $Folder = Split-Path -Parent $Exe }
        elseif ($Dir) { $Folder = $Dir }
    }
    if (-not $Folder) { return }
    $full = Resolve-Path -LiteralPath $Folder -ErrorAction SilentlyContinue
    if (-not $full) { return }
    $prefix = [IO.Path]::GetFullPath($full.Path).TrimEnd('\') + '\'
    $parents = [TestJob]::Parents()
    # A process that handed over to another one and exited is not an ancestor any more; the job still knows it.
    $jobIds = @()
    if ($script:testJob -ne [IntPtr]::Zero) { $jobIds = @([TestJob]::ProcessIds($script:testJob)) }
    foreach ($p in @(Get-Process -ErrorAction SilentlyContinue)) {
        if ($p.Id -eq $PID) { continue }
        $mine = $jobIds -contains [uint32]$p.Id
        if (-not $mine) {
            $cur = [uint32]$p.Id
            for ($i = 0; $i -lt 16 -and $cur -ne 0; $i++) {
                if ($cur -eq [uint32]$PID) { $mine = $true; break }
                if (-not $parents.ContainsKey($cur)) { break }
                $cur = $parents[$cur]
            }
        }
        if (-not $mine) { continue }
        $path = $null
        try { $path = $p.Path } catch {}
        if (-not $path -or -not $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { continue }
        try { $p.Kill() } catch {}
    }
}
