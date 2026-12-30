BeforeAll {
    Import-Module (Join-Path $PSScriptRoot '..\module\Winarchy\Winarchy.psd1') -Force
    Add-Type -Namespace WinarchyTest -Name Cursor -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr LoadCursorFromFile(string path);
[DllImport("user32.dll")] public static extern bool DestroyCursor(System.IntPtr cursor);
'@
}

Describe 'Cursor set' {
    It 'writes files Windows can load' {
        $files = InModuleScope Winarchy -Parameters @{ Dir = "$TestDrive\cursors" } {
            param($Dir)
            Build-WinarchyCursorSet -Colors @{ foreground = '#a9b1d6'; background = '#1a1b26'; accent = '#7aa2f7' } -CacheDir $Dir
        }
        $files.Count | Should -Be 14
        foreach ($file in $files.Values) {
            $handle = [WinarchyTest.Cursor]::LoadCursorFromFile($file)
            $handle | Should -Not -Be ([IntPtr]::Zero) -Because $file
            $null = [WinarchyTest.Cursor]::DestroyCursor($handle)
        }
    }

    It 'leaves a pointer the person chose' {
        InModuleScope Winarchy {
            Test-WinarchyCursorReplaceable -Arrow '%SystemRoot%\cursors\aero_arrow.cur' | Should -BeTrue
            Test-WinarchyCursorReplaceable -Arrow (Join-Path (Get-WinarchyStateDir) 'cursors\AB\default.cur') | Should -BeTrue
            Test-WinarchyCursorReplaceable -Arrow '%SystemRoot%\cursors\aero_arrow_xl.cur' | Should -BeFalse
            Test-WinarchyCursorReplaceable -Arrow 'C:\mine\big.cur' | Should -BeFalse
        }
    }

    It 'keeps the pointer readable when the theme colors are too close' {
        $palette = InModuleScope Winarchy { Get-WinarchyCursorPalette -Colors @{ foreground = '#777777'; background = '#666666'; accent = '#6a6a6a' } }
        $palette.body | Should -Be '#ffffff'
        $palette.edge | Should -Be '#101018'
    }
}
