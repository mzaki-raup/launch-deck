# LaunchDeck

## Introductions

Launch Deck is a portable apps made in rust. It is a small utilities like a macro apps and sync apps.
It run on windows start and run some script for secured drive on startup.
It also can run some sync between folders, network drives, etc.
It settings folder same inside with its executable directory named LaunchDeckData.
It will used small optimum amount of memory, cpu, gpu for better performance.


## Functions and Features

- User can make a macro script to run on startup, scheduled time or real time.
- User can open secured folder like veracrypt, truecrypt at windows startup with some algorithm and password.
- Password for secured folder will save in vault and encrypted along with master password.
- Password for network folder will get from os (saved windows credential).
- User then can sync between secured folder and network folder that have been authenticated/authorized.
- User can set files/folders sync between folders, secured folder, network drive/folders, etc.
- Syncing can have all type of sync like Delta / Rolling Checksum, Wholesale & Timestamp, Conflict-Free Replicated Data Types, Operational Transformation, directionality (one-way vs. two-way) and change-detection mechanics (metadata, checksums, or state tracking), Mirror Sync, Contribute / Backup Sync, Two-Way / Bidirectional Sync, etc.
- User can select individual files sync, filetype sync, all files in folder sync, etc.
- User can set single source to multiple target sync.
- Multiple sync can be set with time scheduler respectively or real time.
- Problem sync can have retry only three time for that scheduled time. For real time sync can have 5 time retry. Duration between both sync type retry can be set by user.
- Apps will have log for error if sync have a problem. 
- Apps also will log error on other macro script. User will be notify if there is an error of each item type for that day or previous day.
- App will run background and system tray.
- Apps will have supervisor if the apps crash, it will restart the apps. If the secured folder script still not done, it will run the secured folder script also.
- Make macro script can have many type.
- Macro script can be run using cmd, bat, powershell, java, javascript, python, cargo, etc.
- One of Macro script type is user can run real time or time scheduled like mouse auto clicker to avoid idle, etc with time interval.
- User can record macro script like left click/right click/middle click mouse on some coordinate in the desktop with different click and interval process, etc. It then will be show the process with coordinate, click interval time, etc before user can save the macro.


And also anything useful/important features for user that you can come out with.


