       IDENTIFICATION DIVISION.
       PROGRAM-ID. READNOIN.
      * READ with no INTO reads into the file's record; NOT AT END runs
      * for each record read and AT END once at the end (ferrobol#6).
      * ferrobol's dialect gives each AT END phrase one statement.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT RN-FILE ASSIGN TO "readnoin.tmp"
               ORGANIZATION IS LINE SEQUENTIAL.
       DATA DIVISION.
       FILE SECTION.
       FD RN-FILE.
       01 F-REC                    PIC X(6).
       WORKING-STORAGE SECTION.
       01 EOF-FLAG                 PIC X VALUE "N".
       01 N                        PIC 9 VALUE 0.
       PROCEDURE DIVISION.
       MAIN-PARA.
           OPEN OUTPUT RN-FILE
           MOVE "one" TO F-REC
           WRITE F-REC
           MOVE "two" TO F-REC
           WRITE F-REC
           CLOSE RN-FILE
           OPEN INPUT RN-FILE
           PERFORM UNTIL EOF-FLAG = "Y"
               READ RN-FILE
                   AT END
                       MOVE "Y" TO EOF-FLAG
                   NOT AT END
                       PERFORM SHOW-REC
               END-READ
           END-PERFORM
           CLOSE RN-FILE
           OPEN INPUT RN-FILE
           READ RN-FILE
               NOT AT END
                   DISPLAY "FIRST " F-REC
           END-READ
           CLOSE RN-FILE
           DISPLAY "READ " N
           STOP RUN.
       SHOW-REC.
           ADD 1 TO N
           DISPLAY "[" F-REC "]".
