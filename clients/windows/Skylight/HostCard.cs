using System.ComponentModel;
using System.Runtime.CompilerServices;
using Microsoft.UI.Xaml;
using Skylight.Core;

namespace Skylight;

/// <summary>One host on the home page.</summary>
public sealed partial class HostCard(SavedHost host, bool saved) : INotifyPropertyChanged {
  public event PropertyChangedEventHandler? PropertyChanged;

  /// <summary>The host. One that is only found on the network has no lasting id.</summary>
  public SavedHost Host { get; private set; } = host;
  public string Name { get; private set => Set(ref field, value); } = host.Name;
  public string Address => Host.Address.Display;
  public string Status { get; private set => Set(ref field, value); } = "";
  public Visibility Saved { get; } = saved ? Visibility.Visible : Visibility.Collapsed;
  public Visibility Online { get; private set => Set(ref field, value); } = Visibility.Collapsed;
  public Visibility Locked { get; private set => Set(ref field, value); } = Visibility.Collapsed;
  public bool Busy { get; private set => Set(ref field, value); }
  public bool Enabled { get; private set => Set(ref field, value); } = true;
  /// <summary>What a screen reader says.</summary>
  public string Spoken { get; private set => Set(ref field, value); } = "";

  /// <summary>Show the current state.</summary>
  public void Update(SavedHost host, bool online, bool connecting, bool streaming) {
    Host = host;
    var paired = host.Fingerprint != null;
    Name = host.Name;
    Status = connecting ? "Connecting…" : !paired ? "Not paired" : online ? "Online" : "Offline";
    Online = online ? Visibility.Visible : Visibility.Collapsed;
    Locked = paired || connecting ? Visibility.Collapsed : Visibility.Visible;
    Busy = connecting;
    Enabled = !streaming;
    Spoken = $"{Name}, {Status}. {(paired ? "Connect" : "Pair")}";
  }

  private void Set<T>(ref T field, T value, [CallerMemberName] string name = "") {
    if (EqualityComparer<T>.Default.Equals(field, value)) return;
    field = value;
    PropertyChanged?.Invoke(this, new(name));
  }
}
