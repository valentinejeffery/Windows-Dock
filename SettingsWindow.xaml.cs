using System.Windows;
using System.Windows.Input;

namespace WinDock;

public partial class SettingsWindow : Window
{
    private readonly DockConfig _config;
    public bool ResetPinnedRequested { get; private set; }

    public SettingsWindow(DockConfig config)
    {
        InitializeComponent();
        _config = config;

        AutoHideCheckBox.IsChecked = _config.AutoHide;
        AppBarCheckBox.IsChecked = _config.ReserveAppBarSpace;
        HideTaskbarCheckBox.IsChecked = _config.HideWindowsTaskbar;
        MagnificationCheckBox.IsChecked = _config.EnableMagnification;
        MagnificationSlider.Value = _config.MagnificationScale;
        IconSizeSlider.Value = _config.BaseIconSize;

        UpdateLabels();
    }

    private void UpdateLabels()
    {
        if (MagnificationValueText != null)
        {
            MagnificationValueText.Text = $"{MagnificationSlider.Value:0.00}x";
        }

        if (IconSizeValueText != null)
        {
            IconSizeValueText.Text = $"{(int)Math.Round(IconSizeSlider.Value)} px";
        }
    }

    private void MagnificationSlider_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        UpdateLabels();
    }

    private void IconSizeSlider_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        UpdateLabels();
    }

    private void TitleBar_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ButtonState == MouseButtonState.Pressed)
        {
            DragMove();
        }
    }

    private void ResetDefaults_Click(object sender, RoutedEventArgs e)
    {
        AutoHideCheckBox.IsChecked = false;
        AppBarCheckBox.IsChecked = true;
        HideTaskbarCheckBox.IsChecked = false;
        MagnificationCheckBox.IsChecked = true;
        MagnificationSlider.Value = 1.65;
        IconSizeSlider.Value = 48;
        ResetPinnedRequested = true;
    }

    private void SaveButton_Click(object sender, RoutedEventArgs e)
    {
        _config.AutoHide = AutoHideCheckBox.IsChecked == true;
        _config.ReserveAppBarSpace = AppBarCheckBox.IsChecked == true;
        _config.HideWindowsTaskbar = HideTaskbarCheckBox.IsChecked == true;
        _config.EnableMagnification = MagnificationCheckBox.IsChecked == true;
        _config.MagnificationScale = Math.Round(MagnificationSlider.Value, 2);
        _config.BaseIconSize = Math.Round(IconSizeSlider.Value);

        DialogResult = true;
        Close();
    }

    private void CancelButton_Click(object sender, RoutedEventArgs e)
    {
        DialogResult = false;
        Close();
    }
}
