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

    It 'gives back only what is still ours, and leaves what was chosen later' {
        InModuleScope Winarchy -Parameters @{ State = "$TestDrive\state" } {
            param($State)
            New-Item -ItemType Directory -Path $State -Force | Out-Null
            $real = $script:WinarchyCursorKey
            $script:WinarchyCursorKey = 'HKCU:\Software\WinarchyTest\Cursors'
            try {
                New-Item -Path $script:WinarchyCursorKey -Force | Out-Null
                Mock Get-WinarchyStateDir { $State }
                Mock Get-WinarchyContrast { 21 }
                Mock Build-WinarchyCursorSet { $files = @{}; foreach ($n in $script:WinarchyCursorRoles.Values) { if ($n) { $files[$n] = "$State\cursors\AB\$n.cur" } }; $files }
                Mock Backup-WinarchyRegistryKey { }
                Mock Update-WinarchyCursorScheme { }
                $arrow = { (Get-Item $script:WinarchyCursorKey).GetValue('Arrow', '', 'DoNotExpandEnvironmentNames') }
                $choose = { param($value) Set-ItemProperty $script:WinarchyCursorKey -Name Arrow -Value $value }
                & $choose 'C:\first.cur'
                Set-ItemProperty $script:WinarchyCursorKey -Name Help -Value 'C:\help.cur'
                Set-ItemProperty $script:WinarchyCursorKey -Name IBeam -Value ''
                Set-WinarchyCursors -Colors @{} -Force
                & $choose 'C:\second.cur'
                Set-WinarchyCursors -Colors @{}
                & $arrow | Should -Be 'C:\second.cur'
                Set-WinarchyCursors -Colors @{} -Force
                & $choose "$State\cursors\AB\default.cur"
                Set-ItemProperty $script:WinarchyCursorKey -Name Hand -Value 'C:\hand.cur'
                Set-WinarchyCursors -Colors @{}
                (Get-Item $script:WinarchyCursorKey).GetValue('Hand') | Should -Be 'C:\hand.cur'
                Set-ItemProperty $script:WinarchyCursorKey -Name Wait -Value ''
                Restore-WinarchyCursors
                & $arrow | Should -Be 'C:\second.cur'
                (Get-Item $script:WinarchyCursorKey).GetValue('Help') | Should -Be 'C:\help.cur'
                (Get-Item $script:WinarchyCursorKey).GetValue('Wait') | Should -Be ''
                (Get-Item $script:WinarchyCursorKey).GetValue('Hand') | Should -Be 'C:\hand.cur'
                Test-WinarchyCursorReplaceable -Arrow '' -BaseSize 64 | Should -BeFalse
            }
            finally {
                $script:WinarchyCursorKey = $real
                Remove-Item 'HKCU:\Software\WinarchyTest' -Recurse -Force
            }
        }
    }

    It 'keeps the pointer readable when the theme colors are too close' {
        $palette = InModuleScope Winarchy { Get-WinarchyCursorPalette -Colors @{ foreground = '#777777'; background = '#666666'; accent = '#6a6a6a' } }
        $palette.body | Should -Be '#ffffff'
        $palette.edge | Should -Be '#101018'
    }
}
