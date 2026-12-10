import Flutter
import UIKit

class SceneDelegate: FlutterSceneDelegate {
  override func scene(
    _ scene: UIScene,
    willConnectTo session: UISceneSession,
    options connectionOptions: UIScene.ConnectionOptions
  ) {
    super.scene(scene, willConnectTo: session, options: connectionOptions)
    for activity in connectionOptions.userActivities {
      if CredentialExchangeChannel.handleUserActivity(activity) {
        break
      }
    }
  }

  override func scene(_ scene: UIScene, continue userActivity: NSUserActivity) {
    if CredentialExchangeChannel.handleUserActivity(userActivity) {
      return
    }
    super.scene(scene, continue: userActivity)
  }
}
